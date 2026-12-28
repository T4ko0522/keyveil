use std::process::Command;

#[test]
fn desktop_processes_cannot_complete_a_connection_or_select_an_alternate_worker() {
    for args in [
        &["--connected", "1"][..],
        &["-o", "LocalCommand=true", "localhost"],
        &["-F", "/dev/null", "localhost"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_keyveil-ssh"))
            .env_clear()
            .env("KEYVEIL_SSH_PROGRAM", "/bin/true")
            .args(args)
            .output()
            .unwrap();
        assert!(!out.status.success() && out.stdout.is_empty());
    }
}
