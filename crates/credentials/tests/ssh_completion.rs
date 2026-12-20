use keyveil_credentials::signing::Listener;
use std::{
    io::{Read, Write},
    process::Command,
};

#[test]
fn successful_local_command_notifies_the_originating_ssh_wrapper() {
    let listener = Listener::bind().unwrap();
    let mut helper = Command::new(env!("CARGO_BIN_EXE_keyveil-ssh"))
        .arg("--connected")
        .arg(std::process::id().to_string())
        .spawn()
        .unwrap();
    let start = std::time::Instant::now();
    let mut stream = loop {
        if let Some(stream) = listener.try_accept() {
            break stream;
        }
        assert!(start.elapsed() < std::time::Duration::from_secs(3));
        std::thread::sleep(std::time::Duration::from_millis(5));
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(2)))
        .unwrap();
    let mut byte = [0];
    stream.read_exact(&mut byte).unwrap();
    assert_eq!(byte, *b"S");
    stream.write_all(b"A").unwrap();
    assert!(helper.wait().unwrap().success());
}

#[test]
fn connection_failure_does_not_turn_into_completion() {
    assert!(
        !Command::new(env!("CARGO_BIN_EXE_keyveil-ssh"))
            .env("KEYVEIL_SSH_PROGRAM", "/nonexistent/keyveil-test-ssh")
            .arg("localhost")
            .status()
            .unwrap()
            .success()
    );
}
