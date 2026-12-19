use std::{
    io::Write,
    process::{Command, Stdio},
};
#[test]
fn assuan_pipe() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_fixture"))
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(b"SETDESC demo%0Arequest\nSETPROMPT PIN\nGETPIN\nSETERROR retry\nGETPIN\nCONFIRM\nBYE\n").unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        out.stdout,
        b"OK ready\nOK\nOK\nD x%25y\nOK\nOK\nERR 83886179 canceled\nERR 83886179 canceled\nOK\n"
    );
}
#[test]
fn ssh_exit_and_payload() {
    for (prompt, ok, response) in [
        (None, true, "x%y\n"),
        (Some("confirm"), false, ""),
        (Some("none"), true, ""),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_fixture"));
        command.env_clear().arg("ssh");
        if let Some(mode) = prompt {
            command.env("SSH_ASKPASS_PROMPT", mode);
        }
        let out = command.output().unwrap();
        assert_eq!(out.status.success(), ok);
        assert_eq!(out.stdout, response.as_bytes());
        assert!(out.stderr.is_empty());
    }
}
