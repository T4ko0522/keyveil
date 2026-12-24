use super::*;
use crate::comparison::{Change, Comparison};
use keyveil_agent::preview::{self, Operation, Source as Origin};
use std::{io::Read, os::unix::fs::OpenOptionsExt, path::Path};

fn dangerous(program: &str, arg: &str) -> bool {
    match program {
        "rm" => {
            arg == "--recursive"
                || (arg.starts_with('-') && !arg.starts_with("--") && arg.contains(['r', 'R']))
        }
        "chmod" | "chown" | "chgrp" => true,
        "systemctl" => matches!(arg, "stop" | "disable" | "mask" | "poweroff" | "reboot"),
        _ => false,
    }
}
pub(super) fn command(
    inv: &Invocation,
    cache: bool,
    warnings: &mut Vec<std::ops::Range<usize>>,
) -> String {
    let mut text = String::from("sudo");
    let program = inv
        .executable
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let args = inv.sudo_arguments(cache);
    let first = args.len() - inv.arguments.len();
    let mut options = true;
    for (index, arg) in args.iter().enumerate() {
        text.push(' ');
        let start = text.len();
        text.push_str(&format!("{arg:?}"));
        if index < first {
            continue;
        }
        if options && arg == "--" {
            options = false;
            continue;
        }
        if (options || program != "rm") && dangerous(program, arg) {
            warnings.push(start..text.len());
        }
    }
    text
}

fn provider_command(args: &[String]) -> String {
    args.iter()
        .map(|arg| {
            // A leading # starts a shell comment. Within a flake reference it separates the host.
            if !arg.is_empty()
                && !arg.starts_with('#')
                && arg
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_+-./:@#".contains(&b))
            {
                arg.clone()
            } else {
                format!("'{}'", arg.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn git_context(cwd: &Path) -> Option<String> {
    let root = cwd.ancestors().find(|dir| dir.join(".git").exists())?;
    let git = root.join(".git");
    if !git.symlink_metadata().ok()?.is_dir() {
        return None;
    }
    let head = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(git.join("HEAD"))
        .ok()?;
    if !head.metadata().ok()?.is_file() {
        return None;
    }
    let mut reference = String::new();
    head.take(1025).read_to_string(&mut reference).ok()?;
    if reference.len() > 1024 {
        return None;
    }
    let branch = reference.trim_end().strip_prefix("ref: refs/heads/")?;
    if branch.is_empty() || branch.chars().any(char::is_control) {
        return None;
    }
    Some(format!(
        "{} · {}",
        root.file_name()?.to_str()?.escape_debug(),
        branch.escape_debug()
    ))
}
fn difference(key: &str, change: Change) -> String {
    match (change.previous, change.current) {
        (Some(a), Some(b)) => format!("{key}  {a:?} → {b:?}"),
        (None, Some(b)) => format!("+ {key}  {b:?}"),
        (Some(a), None) => format!("− {key}  {a:?}"),
        _ => String::new(),
    }
}
fn describe(change: &preview::PlannedChange, ja: bool) -> String {
    let observed = change.observed.file();
    match &change.operation {
        Operation::Package {
            before,
            after,
            size,
        } => {
            let versions = |values: &[String]| {
                if values.is_empty() {
                    "∅".to_string()
                } else {
                    values.join(", ")
                }
            };
            let mut parts = Vec::new();
            if !before.is_empty() || !after.is_empty() {
                parts.push(format!("{} → {}", versions(before), versions(after)));
            }
            if let Some(delta) = size {
                parts.push(delta.clone());
            }
            parts.join(" · ")
        }
        Operation::Permissions { mode } => observed.map_or_else(
            || format!("chmod {mode}"),
            |before| format!("{:04o} → {mode}", before.mode),
        ),
        Operation::Ownership { uid, gid } => {
            let field = |name: &str, value: u32, before: Option<u32>| match before {
                Some(old) => format!("{name} {old} → {value}"),
                None => format!("{name} {value}"),
            };
            [
                uid.map(|v| field("UID", v, observed.map(|s| s.uid))),
                gid.map(|v| field("GID", v, observed.map(|s| s.gid))),
            ]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · ")
        }
        Operation::Remove => match observed {
            Some(file) if ja => format!("パスを削除 · {} B · リンク数 {}", file.size, file.links),
            Some(file) => format!("Unlink · {} B · links {}", file.size, file.links),
            None => if ja { "削除" } else { "Remove" }.to_owned(),
        },
        Operation::Service { action } => {
            let verb = match (action, ja) {
                (preview::ServiceAction::Start, true) => "起動",
                (preview::ServiceAction::Stop, true) => "停止",
                (preview::ServiceAction::Restart, true) => "再起動",
                (preview::ServiceAction::Reload, true) => "再読み込み",
                (preview::ServiceAction::Enable, true) => "有効化",
                (preview::ServiceAction::Disable, true) => "無効化",
                (_, false) => &format!("{action:?}"),
            };
            match &change.observed {
                preview::Observation::Service(state) if ja => format!("現在 {state} · {verb}予定"),
                preview::Observation::Service(state) => format!("Current: {state} · {verb}"),
                _ => verb.to_owned(),
            }
        }
    }
}

pub(crate) fn attach(
    state: &mut OverlayState,
    inv: &Invocation,
    id: &str,
    previous: Option<Comparison>,
    provider: Option<preview::Preview>,
) {
    let ja = state.japanese;
    if let Some(context) = git_context(&inv.cwd) {
        state.details.push_str(&format!("\n{context}"));
    }
    let mut lines = Vec::new();
    let warning = !state.warnings.is_empty();
    if warning {
        let args = state
            .warnings
            .iter()
            .map(|r| &state.command[r.clone()])
            .collect::<Vec<_>>()
            .join(" ");
        lines.push(format!(
            "⚠ {}  {args}",
            if ja { "要確認" } else { "Review" }
        ));
    }
    if let Some(diff) = previous {
        if let Some(change) = diff.executable {
            lines.push(difference(
                if ja {
                    "実行ファイル"
                } else {
                    "Executable"
                },
                change,
            ));
        }
        for (index, change) in diff.arguments {
            lines.push(difference(&format!("argv[{}]", index + 1), change));
        }
    }
    let mut summary = None;
    for plan in preview::collect(inv, id).into_iter().chain(provider) {
        let source = match &plan.source {
            Origin::Native => "Native".to_owned(),
            Origin::Agent => if ja { "AI による申告" } else { "AI claim" }.into(),
            Origin::Provider { tool, command, .. } => {
                state.provider_command = Some(provider_command(command));
                let count = plan.changes.len();
                summary = Some(if ja {
                    format!("パッケージ差分 {count} 件")
                } else {
                    format!("Package diff ({count})")
                });
                format!("Provider · {}", tool.escape_debug())
            }
        };
        for caution in plan.warnings {
            let note = match (caution, ja) {
                (preview::Warning::StateMayChange, true) => "取得後に変わる場合があります",
                (preview::Warning::StateMayChange, false) => "State may change",
                (preview::Warning::UnverifiedClaim, true) => "未検証",
                (preview::Warning::UnverifiedClaim, false) => "Unverified",
            };
            lines.push(format!("{source} · {note}"));
        }
        const DISPLAY_LIMIT: usize = 100;
        for change in plan.changes.iter().take(DISPLAY_LIMIT) {
            let action = describe(change, ja);
            if plan.source == Origin::Native {
                let count = plan.changes.len();
                summary = Some(match change.operation {
                    Operation::Ownership { .. } => if ja {
                        "⚠ 所有者・グループ"
                    } else {
                        "⚠ Ownership"
                    }
                    .into(),
                    Operation::Remove if ja => format!("⚠ 削除 {count} 件"),
                    Operation::Remove => format!("⚠ Remove ({count})"),
                    Operation::Service { .. } => if ja {
                        "⚠ サービス操作"
                    } else {
                        "⚠ Service"
                    }
                    .into(),
                    _ => format!("⚠ {action}"),
                });
            }
            if matches!(change.operation, Operation::Package { .. }) {
                lines.push(format!("  {}  {action}", change.target));
            } else {
                lines.push(format!("  {:?}  {action}", change.target));
            }
        }
        if let Some(more) = plan.changes.len().checked_sub(DISPLAY_LIMIT)
            && more != 0
        {
            lines.push(if ja {
                format!("ほか {more} 件を省略")
            } else {
                format!("{more} more omitted")
            });
        }
    }
    if !lines.is_empty() {
        let title = match (warning, ja) {
            (true, true) => "⚠ 要確認",
            (true, false) => "⚠ Review",
            (false, true) => "変更予定",
            (false, false) => "Changes",
        };
        state.plan = Some((
            summary.unwrap_or_else(|| title.into()),
            format!("{}\n{}", state.details, lines.join("\n")),
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn flags_and_nested_paths_remain_literal() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join(".git")).unwrap();
        std::fs::write(
            tmp.path().join(".git/HEAD"),
            "ref: refs/heads/topic/preview\n",
        )
        .unwrap();
        let inv = Invocation::parse(
            &[
                "--impact",
                "test",
                "--",
                "/bin/rm",
                "-rf",
                "--",
                "-rf",
                "two words",
            ]
            .map(str::to_owned),
            tmp.path().into(),
        )
        .unwrap();
        let mut state = OverlayState::new(Scene::Agent);
        state.command = command(&inv, false, &mut state.warnings);
        attach(&mut state, &inv, "test", None, None);
        assert!(state.details.contains("topic/preview"));
        assert!(
            state
                .warnings
                .iter()
                .any(|range| &state.command[range.clone()] == "\"-rf\"")
        );
        assert_eq!(state.warnings.len(), 1);
        assert!(state.command.ends_with("\"two words\""));
        assert!(state.plan.unwrap().1.contains("-rf"));
    }
    #[test]
    fn native_and_declared_plans_cannot_replace_each_other_or_the_command() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("file"), "private-file-content").unwrap();
        let chmod = keyveil_core::host::Program::Chmod.path().to_str().unwrap();
        let inv=Invocation::parse(&["--impact","test","--plan-json",r#"{"changes":[{"target":"file","operation":{"type":"permissions","mode":"0777"}}]}"#,"--",chmod,"600","file"].map(str::to_owned),tmp.path().into()).unwrap();
        let mut state = OverlayState::new(Scene::Agent);
        state.japanese = true;
        state.command = command(&inv, true, &mut state.warnings);
        attach(&mut state, &inv, "id", None, None);
        let plan = state.plan.unwrap().1;
        assert!(plan.contains("Native") && plan.contains("0600"));
        assert!(plan.contains("AI による申告") && plan.contains("0777"));
        assert!(!plan.contains("private-file-content"));
        assert!(!state.command.contains("0777"));
    }

    #[test]
    fn removal_counts_names_without_claiming_freed_space() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("a"), "secret").unwrap();
        std::fs::hard_link(tmp.path().join("a"), tmp.path().join("b")).unwrap();
        let rm = keyveil_core::host::Program::Rm.path().to_str().unwrap();
        let inv = Invocation::parse(
            &["--impact", "test", "--", rm, "a", "b"].map(str::to_owned),
            tmp.path().into(),
        )
        .unwrap();
        let mut state = OverlayState::new(Scene::Agent);
        state.command = command(&inv, false, &mut state.warnings);
        attach(&mut state, &inv, "id", None, None);
        let (summary, details) = state.plan.unwrap();
        assert!(summary.contains("削除 2 件"));
        assert_eq!(details.matches("6 B").count(), 2);
        assert!(details.contains("リンク数 2"));
        assert!(!details.contains("secret") && !details.contains("解放"));
    }

    #[test]
    fn ownership_distinguishes_observations_from_claims() {
        let mut change = preview::PlannedChange {
            target: "a".into(),
            operation: Operation::Ownership {
                uid: Some(23),
                gid: None,
            },
            observed: preview::Observation::File(preview::FileState {
                uid: 71,
                gid: 3,
                mode: 0o640,
                size: 0,
                links: 1,
            }),
        };
        assert_eq!(describe(&change, true), "UID 71 → 23");
        change.observed = preview::Observation::Unobserved;
        assert_eq!(describe(&change, true), "UID 23");
    }

    #[test]
    fn observed_unit_state_is_not_a_predicted_result() {
        let mut change = preview::PlannedChange {
            target: "demo.service".into(),
            operation: Operation::Service {
                action: preview::ServiceAction::Stop,
            },
            observed: preview::Observation::Service("active".into()),
        };
        assert_eq!(describe(&change, true), "現在 active · 停止予定");
        change.observed = preview::Observation::Unobserved;
        assert_eq!(describe(&change, true), "停止");
    }
}

#[cfg(test)]
mod provider_tests {
    use super::*;
    use preview::{Binding, PackageChange, ProviderAdapter, ProviderPlan};

    struct Fixture;
    #[test]
    fn provider_command_quotes_paths_for_copying_and_keeps_argument_order() {
        for (args, expected) in [
            (vec!["nh", "os", "switch"], "nh os switch"),
            (
                vec!["nh", "os", "switch", "/tmp/flake#desktop", "-a"],
                "nh os switch /tmp/flake#desktop -a",
            ),
            (
                vec!["nh", "os", "switch", "--ask", "./two words#desktop"],
                "nh os switch --ask './two words#desktop'",
            ),
            (
                vec!["nh", "os", "switch", "./it's $(pwd)"],
                r"nh os switch './it'\''s $(pwd)'",
            ),
            (vec!["nh", "os", "switch", "#host"], "nh os switch '#host'"),
        ] {
            assert_eq!(
                provider_command(&args.into_iter().map(str::to_owned).collect::<Vec<_>>()),
                expected
            );
        }
    }

    impl ProviderAdapter for Fixture {
        fn preview(&self, binding: &Binding) -> Option<ProviderPlan> {
            ProviderPlan::packages(
                binding,
                "example",
                ["nh", "os", "switch", "--ask", ".#desktop"]
                    .map(str::to_owned)
                    .to_vec(),
                vec![
                    PackageChange {
                        name: "one".into(),
                        before: vec![],
                        after: vec!["1".into()],
                        size: Some("+1.1 MiB".into()),
                    },
                    PackageChange {
                        name: "two".into(),
                        before: vec!["2".into()],
                        after: vec![],
                        size: None,
                    },
                    PackageChange {
                        name: "three".into(),
                        before: vec!["3".into()],
                        after: vec!["4".into()],
                        size: None,
                    },
                    PackageChange {
                        name: "four".into(),
                        before: vec![],
                        after: vec![],
                        size: Some("-10 KiB".into()),
                    },
                ],
                preview::ProviderMetrics {
                    size: Some((18_874_368, 5_872_026)),
                    elapsed: Some(std::time::Duration::from_secs(83)),
                },
            )
        }
    }

    #[test]
    fn package_changes_keep_the_real_command_and_source_visible() {
        let inv = Invocation::parse(
            &["--impact", "example", "--", "/test/worker", "literal"].map(str::to_owned),
            "/tmp".into(),
        )
        .unwrap();
        let plan = ProviderPlan::bind(&Binding::new("id", &inv), &Fixture).unwrap();
        let mut state = OverlayState::new(Scene::Agent);
        state.command = command(&inv, false, &mut state.warnings);
        state.japanese = true;
        attach(&mut state, &inv, "id", None, Some(plan));
        assert!(state.command.ends_with("\"/test/worker\" \"literal\""));
        let (summary, details) = state.plan.unwrap();
        assert!(summary.contains("4"));
        assert!(details.contains("Provider · example"));
        for part in ["∅ → 1", "2 → ∅", "3 → 4", "+1.1 MiB", "-10 KiB"] {
            assert!(details.contains(part), "{part}");
        }
    }
}
