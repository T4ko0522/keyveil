use std::process::{Command, Stdio};

#[test]
fn a_standalone_process_cannot_open_a_dialog() {
    let output = Command::new(env!("CARGO_BIN_EXE_keyveil-plugin-pkcs11"))
        .args(["piv", "3"])
        .stdin(Stdio::piped())
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(output.stdout.is_empty() && output.stderr.is_empty());
}
