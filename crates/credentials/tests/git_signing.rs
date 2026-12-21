use std::{ffi::OsString, process::Command};

#[test]
fn non_signing_invocations_preserve_backend_arguments_and_output() {
    // The Rust test runner serves as an inert backend with deterministic output.
    // Its argument errors also detect any status-fd injected by the wrapper.
    let backend = std::env::current_exe().unwrap();
    for args in [
        vec![OsString::from("--list")],
        vec!["--status-fd=1".into(), "--verify".into()],
    ] {
        let direct = Command::new(&backend).args(&args).output().unwrap();
        let wrapped = Command::new(env!("CARGO_BIN_EXE_keyveil-gpg"))
            .env("KEYVEIL_GPG_PROGRAM", &backend)
            .args(&args)
            .output()
            .unwrap();
        assert_eq!(wrapped.status, direct.status, "{args:?}");
        assert_eq!(wrapped.stdout, direct.stdout, "{args:?}");
        assert_eq!(wrapped.stderr, direct.stderr, "{args:?}");
    }
}
