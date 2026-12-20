use std::process::{Command, Stdio};

fn timestamp(ms: u64) -> String {
    format!("@{}.{:03}", ms / 1000, ms % 1000)
}

// Only sudo's final failure summary counts. Individual PAM modules can fail
// before another module succeeds. Never return journal contents to Keyveil.
pub(super) fn query(pid: u32, unit: &str, since: u64, until: u64) -> Command {
    const SUMMARY: &str = concat!(
        r"--grep=^[ \t]*[^:;\s]+[ \t]+:[ \t]+",
        r"(?:[1-9][0-9]* incorrect password attempts?|authentication failure|",
        r"PAM authentication error: Authentication failure)(?:[ \t]*;|$)",
    );
    let mut cmd = Command::new("/run/current-system/sw/bin/timeout");
    cmd.args([
        "--signal=KILL",
        "0.5s",
        "/run/current-system/sw/bin/journalctl",
    ])
    .args(["--quiet", "--no-pager", "--lines=1", "--case-sensitive=yes"])
    .args(["--since", &timestamp(since), "--until", &timestamp(until)])
    .args([
        SUMMARY,
        "_TRANSPORT=syslog",
        "_COMM=sudo",
        "SYSLOG_IDENTIFIER=sudo",
    ])
    .arg(format!("_PID={pid}"))
    .arg(format!("_SYSTEMD_USER_UNIT={unit}"))
    .stdin(Stdio::null())
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    cmd
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    #[ignore = "requires NixOS systemd-journal-remote"]
    fn only_this_sudo_process_can_report_rejection() {
        let tmp = tempfile::tempdir().unwrap();
        let file = tmp.path().join("fixture.journal");
        let mut writer =
            Command::new("/run/current-system/systemd/lib/systemd/systemd-journal-remote")
                .arg("--output")
                .arg(&file)
                .arg("-")
                .stdin(Stdio::piped())
                .spawn()
                .unwrap();
        let mut input = writer.stdin.take().unwrap();
        for (pid, message) in [
            (
                42,
                "test : 1 incorrect password attempt ; TTY=pts/1 ; USER=root",
            ),
            (
                43,
                "test : TTY=pts/1 ; USER=root ; COMMAND=echo 1 incorrect password attempt",
            ),
            (44, "pam_unix(sudo:auth): authentication failure"),
        ] {
            writeln!(input, "__REALTIME_TIMESTAMP=1700000000500000").unwrap();
            writeln!(input, "__MONOTONIC_TIMESTAMP=12345678").unwrap();
            writeln!(input, "_BOOT_ID=11111111111111111111111111111111").unwrap();
            writeln!(input, "_PID={pid}\n_COMM=sudo").unwrap();
            writeln!(input, "_SYSTEMD_USER_UNIT=keyveil-sudo-test.service").unwrap();
            writeln!(input, "_TRANSPORT=syslog\nSYSLOG_IDENTIFIER=sudo").unwrap();
            writeln!(input, "MESSAGE={message}\n").unwrap();
        }
        drop(input);
        assert!(writer.wait().unwrap().success());
        let denied = |pid, unit, since| {
            let mut cmd = query(pid, unit, since, 1700000001000);
            cmd.arg("--file").arg(&file).status().unwrap().success()
        };
        assert!(denied(42, "keyveil-sudo-test.service", 1700000000000));
        assert!(!denied(42, "other.service", 1700000000000));
        assert!(!denied(42, "keyveil-sudo-test.service", 1700000000600));
        for pid in [43, 44, 45] {
            assert!(!denied(pid, "keyveil-sudo-test.service", 1700000000000));
        }
    }
}
