//! Claude Code and Codex PreToolUse. This hook can deny or abstain, never permit.
use serde::Deserialize;
use std::io::Read;
use zeroize::Zeroizing;
#[derive(Deserialize)]
struct Hook {
    hook_event_name: String,
    tool_name: String,
    tool_input: Input,
}
#[derive(Deserialize)]
struct Input {
    command: String,
}

fn handle(harness: &str, bytes: &[u8]) -> bool {
    let Ok(hook) = serde_json::from_slice::<Hook>(bytes) else {
        return false;
    };
    let command = Zeroizing::new(hook.tool_input.command);
    if hook.hook_event_name != "PreToolUse" || hook.tool_name != "Bash" {
        return false;
    }
    if direct_elevation(&command) {
        return true;
    }
    // Display metadata must never affect a denial, even if the config is unreadable.
    if harness == "codex"
        && keyveil_core::Config::load().is_ok_and(|c| c.agent_sudo.codex_tool_model)
    {
        let _ = crate::codex_hook::record(bytes);
    }
    false
}

fn direct_elevation(command: &str) -> bool {
    // A small literal subset. Leave shell evaluation and compound expressions alone.
    let mut program = Zeroizing::new(String::new());
    let mut first_word = true;
    let mut word_started = false;
    let mut quote = None;
    for ch in command.chars() {
        if (ch.is_control() && ch != '\t') || (quote != Some('\'') && "\\$\x60".contains(ch)) {
            return false;
        }
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else if first_word {
                program.push(ch);
            }
        } else if ch == '\'' || ch == '"' {
            quote = Some(ch);
            word_started = true;
        } else if ch.is_ascii_whitespace() {
            if word_started {
                first_word = false;
            }
        } else if "&;|<>(){}*?[]#".contains(ch) {
            return false;
        } else if first_word {
            program.push(ch);
            word_started = true;
        }
    }
    quote.is_none()
        && (matches!(program.as_str(), "sudo" | "pkexec")
            || (program.starts_with('/')
                && matches!(program.rsplit('/').next(), Some("sudo" | "pkexec"))))
}

pub fn run(harness: &str) -> u8 {
    const MAX: usize = 128 * 1024;
    let mut bytes = Zeroizing::new(Vec::with_capacity(MAX + 1));
    if std::io::stdin()
        .lock()
        .take(MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .is_ok()
        && bytes.len() <= MAX
        && handle(harness, &bytes)
    {
        eprintln!(
            "管理操作は keyveil sudo --impact '操作の影響' -- /絶対パス/コマンド 引数... で依頼してください。拒否・取消後は再試行しないでください。"
        );
        2
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_direct_bash_elevation_is_denied() {
        for (cmd, denied) in [
            ("sudo id", true),
            (" /run/wrappers/bin/sudo -n whoami", true),
            ("pkexec /usr/bin/id", true),
            ("sudo echo 'a b'", true),
            ("keyveil sudo --impact test -- /bin/echo", false),
            ("echo sudo", false),
            ("sudo id && echo x", false),
            ("sudo $(cmd)", false),
            ("sudo 'x", false),
            ("sudo id\nwhoami", false),
            ("alias sudo=thing", false),
            ("echo x | sudo tee /etc/x", false),
        ] {
            let request = serde_json::json!({"hook_event_name":"PreToolUse","tool_name":"Bash","tool_input":{"command":cmd}});
            assert_eq!(handle("claude", request.to_string().as_bytes()), denied);
        }
        for bytes in [b"{}".as_slice(), b"bad", br#"{"hook_event_name":"PreToolUse","tool_name":"Read","tool_input":{"command":"sudo id"}}"#] {
            assert!(!handle("claude", bytes));
        }
    }
}
