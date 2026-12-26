//! Only the exact hook recorded at installation can be updated or removed.
mod files;
mod render;
use render::{hook, plugin};
use serde_json::json;
use std::{
    fs::{self, File},
    io,
    os::unix::fs::{DirBuilderExt, MetadataExt},
    path::Path,
};
use zeroize::Zeroizing;
/// The persistent executable and the runtime needed to launch it after installation.
pub enum Launcher {
    Native(std::path::PathBuf),
    AppImage(std::path::PathBuf),
}

impl Launcher {
    fn record(&self) -> io::Result<String> {
        let (path, appimage) = match self {
            Self::Native(path) => (path, false),
            Self::AppImage(path) => (path, true),
        };
        let path = path.to_str().ok_or(INVALID)?;
        render::validate_path(path)?;
        if appimage {
            Ok(serde_json::to_string(&render::AppImage {
                appimage: path.into(),
            })?)
        } else {
            Ok(path.into())
        }
    }
}

const INVALID: io::ErrorKind = io::ErrorKind::InvalidData;
const MAX: usize = 1024 * 1024;
#[derive(Clone, Copy, PartialEq, Eq)]
enum Harness {
    Claude,
    Codex,
    OpenCode,
    Pi,
}

impl Harness {
    fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::OpenCode => "opencode",
            Self::Pi => "pi",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Claude => "Claude Code",
            Self::Codex => "Codex",
            Self::OpenCode => "OpenCode",
            Self::Pi => "Pi",
        }
    }

    fn filename(self) -> &'static str {
        match self {
            Self::Claude => "settings.json",
            Self::Codex => "hooks.json",
            Self::OpenCode | Self::Pi => "keyveil-pre-tool-use.js",
        }
    }

    fn event(self) -> &'static str {
        match self {
            Self::Claude | Self::Codex => "PreToolUse (Bash)",
            Self::OpenCode => "execute.before (shell)",
            Self::Pi => "tool_call (bash)",
        }
    }

    fn directory(self) -> io::Result<std::path::PathBuf> {
        if self == Self::Pi {
            if let Some(dir) = std::env::var_os("PI_CODING_AGENT_DIR") {
                let path = std::path::PathBuf::from(dir);
                return if path.is_absolute() {
                    Ok(path)
                } else {
                    Err(INVALID.into())
                };
            }
            return Ok(
                std::path::PathBuf::from(std::env::var_os("HOME").ok_or(INVALID)?)
                    .join(".pi/agent"),
            );
        }
        if self == Self::OpenCode {
            let config = match std::env::var_os("XDG_CONFIG_HOME") {
                Some(config) => std::path::PathBuf::from(config),
                None => std::path::PathBuf::from(std::env::var_os("HOME").ok_or(INVALID)?)
                    .join(".config"),
            };
            return if config.is_absolute() {
                Ok(config.join("opencode"))
            } else {
                Err(INVALID.into())
            };
        }
        if self == Self::Codex
            && let Some(dir) = std::env::var_os("CODEX_HOME")
        {
            let path = std::path::PathBuf::from(dir);
            return if path.is_absolute() {
                Ok(path)
            } else {
                Err(INVALID.into())
            };
        }
        Ok(
            std::path::PathBuf::from(std::env::var_os("HOME").ok_or(INVALID)?)
                .join(format!(".{}", self.name())),
        )
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Action {
    Status,
    Install,
    Uninstall,
}
#[derive(Debug, PartialEq, Eq)]
enum State {
    Add,
    Update,
    Remove,
    Absent,
    Installed,
    Orphan,
    Recover,
}

fn ensure_directory(path: &Path, create: bool) -> io::Result<bool> {
    match fs::symlink_metadata(path) {
        Err(err) if err.kind() == io::ErrorKind::NotFound => {
            if !create {
                return Ok(false);
            }
            fs::DirBuilder::new().mode(0o700).create(path)?;
            Ok(true)
        }
        Ok(m)
            if m.is_dir()
                && m.uid() == rustix::process::geteuid().as_raw()
                && m.mode() & 0o022 == 0 =>
        {
            Ok(true)
        }
        _ => Err(INVALID.into()),
    }
}

type Content = Zeroizing<Vec<u8>>;

fn manage_for(
    dir: &Path,
    executable: &str,
    action: Action,
    apply: bool,
    harness: Harness,
) -> io::Result<State> {
    if !dir.is_absolute() {
        return Err(INVALID.into());
    }
    render::validate(executable)?;
    let creating = action == Action::Install && apply;
    let missing = if action == Action::Install {
        State::Add
    } else {
        State::Absent
    };
    let plugin_dir = match harness {
        Harness::OpenCode => Some(dir.join("plugins")),
        Harness::Pi => Some(dir.join("extensions")),
        _ => None,
    };
    if plugin_dir.is_some() && !ensure_directory(dir.parent().ok_or(INVALID)?, creating)? {
        return Ok(missing);
    }
    if !ensure_directory(dir, creating)? {
        return Ok(missing);
    }
    if let Some(path) = &plugin_dir
        && !ensure_directory(path, creating)?
    {
        return Ok(missing);
    }
    let dir = plugin_dir.as_deref().unwrap_or(dir);
    let lock = File::open(dir)?;
    if apply {
        lock.try_lock().map_err(|_| INVALID)?;
    }
    let path = dir.join(harness.filename());
    let marker = dir.join(".keyveil-pre-tool-use");
    let original = files::load(&path)?;
    let marker_bytes = files::load(&marker)?;
    let raw = marker_bytes.as_ref().map(|s| s.as_slice());
    let owner = files::Owner::read(raw, &path, original.is_some())?;
    let recorded = owner.executable.as_deref();
    let before = original.as_ref().map(|s| s.as_slice());
    let plan = |recorded| {
        if plugin_dir.is_some() {
            plugin_plan(before, recorded, executable, action, harness)
        } else {
            json_plan(before, recorded, executable, action, harness)
        }
    };
    let (state, after) = match plan(recorded)? {
        // The first install may have published its marker but not the hook.
        (State::Orphan, _) if action == Action::Install => plan(None)?,
        (State::Absent, _) if owner.pending => (State::Orphan, None),
        (State::Installed, _) if owner.pending => (State::Recover, None),
        plan => plan,
    };
    if !apply || matches!(state, State::Installed | State::Absent) {
        return Ok(state);
    }
    let target = (action == Action::Install).then_some(executable.as_bytes());
    let record = files::Edit::new(&marker, raw, target)?;
    if matches!(state, State::Orphan | State::Recover) {
        if files::load(&path)? != original {
            return Err(INVALID.into());
        }
        record.apply()?;
    } else {
        let registration = files::Edit::new(&path, before, after.as_ref().map(|s| s.as_slice()))?;
        let previous = recorded.filter(|_| state != State::Add);
        files::commit(record, registration, previous)?;
    }
    Ok(state)
}

fn plugin_plan(
    original: Option<&[u8]>,
    recorded: Option<&str>,
    executable: &str,
    action: Action,
    harness: Harness,
) -> io::Result<(State, Option<Content>)> {
    let installed = recorded.map(|path| plugin(path, harness)).transpose()?;
    if original.is_none() && installed.is_some() {
        return Ok((State::Orphan, None));
    }
    if original != installed.as_deref() {
        return Err(INVALID.into());
    }
    let state = match (action, original) {
        (Action::Install, None) => State::Add,
        (_, None) => return Ok((State::Absent, None)),
        (Action::Uninstall, Some(_)) => return Ok((State::Remove, None)),
        (_, Some(_)) if recorded == Some(executable) => return Ok((State::Installed, None)),
        _ => State::Update,
    };
    Ok((state, Some(Zeroizing::new(plugin(executable, harness)?))))
}

fn json_plan(
    original: Option<&[u8]>,
    recorded: Option<&str>,
    executable: &str,
    action: Action,
    harness: Harness,
) -> io::Result<(State, Option<Content>)> {
    let installed = recorded.map(|path| hook(path, harness)).transpose()?;
    let mut settings = crate::json::parse(original.unwrap_or(b"{}")).ok_or(INVALID)?;
    let root = settings.as_object_mut().ok_or(INVALID)?;
    if harness == Harness::Claude
        && let Some(disabled) = root.get("disableAllHooks")
        && disabled.as_bool().ok_or(INVALID)?
        && action != Action::Uninstall
    {
        return Err(INVALID.into());
    }
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| json!({}))
        .as_object_mut()
        .ok_or(INVALID)?;
    let groups = hooks
        .entry("PreToolUse")
        .or_insert_with(|| json!([]))
        .as_array_mut()
        .ok_or(INVALID)?;
    let mut ours = None;
    let command = format!("pre-tool-use {}", harness.name());
    for (i, group) in groups.iter().enumerate() {
        let entries = group["hooks"].as_array().ok_or(INVALID)?;
        if entries.iter().any(|item| {
            item["command"]
                .as_str()
                .is_some_and(|s| s.contains(&command))
        }) && (installed.as_ref() != Some(group) || ours.replace(i).is_some())
        {
            return Err(INVALID.into());
        }
    }
    if installed.is_some() && ours.is_none() {
        return Ok((State::Orphan, None));
    }
    let state = match (action, ours) {
        (Action::Install, None) => {
            groups.push(hook(executable, harness)?);
            State::Add
        }
        (Action::Uninstall, Some(i)) => {
            groups.remove(i);
            State::Remove
        }
        (_, None) => return Ok((State::Absent, None)),
        (_, Some(_)) if recorded == Some(executable) => return Ok((State::Installed, None)),
        (_, Some(i)) => {
            groups[i] = hook(executable, harness)?;
            State::Update
        }
    };
    if groups.is_empty() {
        hooks.remove("PreToolUse");
    }
    if hooks.is_empty() {
        root.remove("hooks");
    }
    let mut bytes = Zeroizing::new(serde_json::to_vec_pretty(&settings)?);
    bytes.push(b'\n');
    if bytes.len() > MAX {
        return Err(INVALID.into());
    }
    Ok((state, Some(bytes)))
}

pub fn run(args: &[String], launcher: &Launcher) -> io::Result<u8> {
    let (action, apply, harnesses) = match args {
        [a] if a == "status" => (
            Action::Status,
            false,
            vec![
                Harness::Claude,
                Harness::Codex,
                Harness::OpenCode,
                Harness::Pi,
            ],
        ),
        [a, b, rest @ ..]
            if matches!(b.as_str(), "claude" | "codex" | "opencode" | "pi")
                && (rest.is_empty() || rest == ["--apply"]) =>
        {
            (
                match a.as_str() {
                    "install" => Action::Install,
                    "uninstall" => Action::Uninstall,
                    _ => return Err(io::ErrorKind::InvalidInput.into()),
                },
                !rest.is_empty(),
                vec![match b.as_str() {
                    "claude" => Harness::Claude,
                    "codex" => Harness::Codex,
                    "opencode" => Harness::OpenCode,
                    _ => Harness::Pi,
                }],
            )
        }
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let executable = launcher.record()?;
    let mut result = 0;
    for harness in harnesses {
        if harness == Harness::Claude && std::env::var_os("CLAUDE_CONFIG_DIR").is_some() {
            eprintln!("Claude Code の独自設定ディレクトリは対象外です。");
            result = 1;
            continue;
        }
        result |= report(harness, &executable, action, apply);
    }
    Ok(result)
}

fn report(harness: Harness, executable: &str, action: Action, apply: bool) -> u8 {
    let Ok(dir) = harness.directory() else {
        eprintln!(
            "{} の設定ディレクトリには絶対パスを指定してください。",
            harness.label()
        );
        return 1;
    };
    match manage_for(&dir, executable, action, apply, harness) {
        Ok(State::Update) if action == Action::Status => {
            println!(
                "{} · {} · 配置先または起動方式が変わりました。keyveil agents install {} --apply で更新してください。",
                harness.label(),
                harness.event(),
                harness.name()
            );
            1
        }
        Ok(State::Recover) if action == Action::Status => {
            println!(
                "{} · {} · 登録の変更が中断されました。keyveil agents install {} --apply で復旧できます。",
                harness.label(),
                harness.event(),
                harness.name()
            );
            1
        }
        Ok(state) => {
            println!(
                "{} · {} · {}",
                harness.label(),
                harness.event(),
                match state {
                    State::Installed =>
                        "導入済み。ハーネスでフックの有効化と信頼状態を確認してください。",
                    State::Orphan if apply && action == Action::Uninstall =>
                        "孤立した管理記録だけを削除しました。",
                    State::Orphan =>
                        "登録と管理記録が不一致。agents uninstall に対象と --apply を指定すると管理記録のみ削除できます。",
                    State::Absent => "未導入",
                    State::Add if !apply => "+ [--apply で適用]",
                    State::Update if !apply => "配置先または起動方式を更新 [--apply で適用]",
                    State::Update =>
                        "配置先または起動方式を更新しました。ハーネスで信頼状態を確認してください。",
                    State::Recover if !apply => "管理記録を復元 [--apply で適用]",
                    State::Recover => "管理記録を復元しました。",
                    State::Remove if !apply => "- [--apply で適用]",
                    State::Add =>
                        "導入しました。ハーネスでフックの有効化と信頼状態を確認してください。",
                    State::Remove => "解除しました。",
                }
            );
            u8::from(state == State::Orphan && action == Action::Status)
        }
        Err(_) => {
            eprintln!(
                "{} の設定形式、管理元、競合または書き込み権限を確認してください。",
                harness.label()
            );
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    fn manage(dir: &Path, executable: &str, action: Action, apply: bool) -> io::Result<State> {
        manage_for(dir, executable, action, apply, Harness::Claude)
    }

    #[test]
    fn invalid_executable_paths_never_create_settings() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join("config");
        for path in [
            "relative/keyveil",
            "",
            "/tmp/key\0veil",
            "/tmp/key\rveil",
            "/tmp/key\nveil",
            "/tmp/key\tveil",
            "/tmp/key\u{7f}veil",
            "/tmp/key\u{85}veil",
        ] {
            for harness in [
                Harness::Claude,
                Harness::Codex,
                Harness::OpenCode,
                Harness::Pi,
            ] {
                assert!(manage_for(&dir, path, Action::Install, true, harness).is_err());
                assert!(!dir.exists());
            }
        }
    }

    #[test]
    fn opencode_edited_or_unowned_plugins_are_preserved() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".config/opencode");
        let change =
            |action, apply| manage_for(&dir, "/bin/keyveil", action, apply, Harness::OpenCode);
        assert_eq!(change(Action::Install, false).unwrap(), State::Add);
        assert!(!dir.exists());
        assert_eq!(change(Action::Install, true).unwrap(), State::Add);
        let path = dir.join("plugins/keyveil-pre-tool-use.js");
        let original = fs::read(&path).unwrap();
        fs::write(&path, b"// user change\n").unwrap();
        assert!(change(Action::Install, true).is_err());
        assert!(change(Action::Uninstall, true).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"// user change\n");
        fs::write(&path, &original).unwrap();
        fs::remove_file(dir.join("plugins/.keyveil-pre-tool-use")).unwrap();
        assert!(change(Action::Uninstall, true).is_err());
        assert_eq!(fs::read(&path).unwrap(), original);
    }
    #[test]
    fn preview_idempotence_and_user_edits_survive_removal() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".claude");
        fs::create_dir(&dir).unwrap();
        let file = dir.join("settings.json");
        let prior = include_bytes!("../../../integrations/claude/settings.json");
        fs::write(&file, prior).unwrap();
        let change = |action, apply| manage(&dir, "/opt/bin/keyveil", action, apply);
        assert_eq!(change(Action::Install, false).unwrap(), State::Add);
        assert_eq!(fs::read(&file).unwrap(), prior);
        assert_eq!(change(Action::Install, true).unwrap(), State::Add);
        let mut settings: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        assert_eq!(change(Action::Install, true).unwrap(), State::Installed);
        settings["permissions"] = json!({"deny":["Bash(id)"]});
        settings["hooks"]["PreToolUse"]
            .as_array_mut()
            .unwrap()
            .push(json!({"hooks":[{"type":"command","command":"user-check"}]}));
        fs::write(&file, settings.to_string()).unwrap();
        assert_eq!(change(Action::Uninstall, true).unwrap(), State::Remove);
        settings["hooks"]["PreToolUse"]
            .as_array_mut()
            .unwrap()
            .remove(0);
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&file).unwrap()).unwrap(),
            settings
        );
        assert_eq!(change(Action::Uninstall, true).unwrap(), State::Absent);
    }

    #[test]
    fn disabling_hooks_does_not_prevent_removing_our_registration() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let change = |action, apply| manage(dir.path(), "/bin/keyveil", action, apply);
        let mut user =
            json!({"hooks":{"PreToolUse":[{"hooks":[{"type":"command","command":"user-check"}]}]}});
        fs::write(&path, user.to_string()).unwrap();
        assert_eq!(change(Action::Install, true).unwrap(), State::Add);
        let mut current: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        current["disableAllHooks"] = true.into();
        user["disableAllHooks"] = true.into();
        fs::write(&path, current.to_string()).unwrap();

        assert_eq!(change(Action::Uninstall, false).unwrap(), State::Remove);
        assert_eq!(fs::read_to_string(&path).unwrap(), current.to_string());
        assert_eq!(change(Action::Uninstall, true).unwrap(), State::Remove);
        assert!(!dir.path().join(".keyveil-pre-tool-use").exists());
        assert!(change(Action::Install, true).is_err());
        assert_eq!(
            serde_json::from_slice::<Value>(&fs::read(&path).unwrap()).unwrap(),
            user
        );
    }

    #[test]
    fn interrupted_install_can_be_cleaned_up_without_touching_settings() {
        let dir = tempfile::tempdir().unwrap();
        let marker = dir.path().join(".keyveil-pre-tool-use");
        fs::write(&marker, "/bin/keyveil").unwrap();
        let path = dir.path().join("settings.json");
        fs::write(&path, b"{}").unwrap();
        assert_eq!(
            manage(dir.path(), "/bin/keyveil", Action::Uninstall, false).unwrap(),
            State::Orphan
        );
        assert!(marker.exists());
        assert_eq!(
            manage(dir.path(), "/bin/keyveil", Action::Uninstall, true).unwrap(),
            State::Orphan
        );
        assert!(!marker.exists());
        assert_eq!(fs::read(&path).unwrap(), b"{}");
    }

    #[test]
    fn invalid_managed_and_unowned_files_are_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for bytes in [
            "{",
            r#"{"disableAllHooks":"true"}"#,
            r#"{"hooks":null}"#,
            r#"{"hooks":{},"hooks":{}}"#,
            r#"{"hooks":{"PreToolUse":[{"hooks":[{"command":"keyveil pre-tool-use claude"}]}]}}"#,
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(manage(dir.path(), "/bin/keyveil", Action::Install, true).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bytes);
        }
        fs::remove_file(&path).unwrap();
        std::os::unix::fs::symlink("/nix/store/example", &path).unwrap();
        assert!(manage(dir.path(), "/bin/keyveil", Action::Install, true).is_err());
        assert!(path.is_symlink());
    }
}
