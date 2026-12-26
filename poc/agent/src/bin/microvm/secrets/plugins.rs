//! Parent-side drivers for the real, disposable plugin input processes.
use super::{Action, Process, check_clean, exercise, wait_idle};
use std::{
    env,
    io::{self, Read, Write},
    net::Shutdown,
    os::{fd::OwnedFd, unix::net::UnixStream},
    path::PathBuf,
    process::{Command, Stdio},
    time::Duration,
};

pub(super) fn run(parent: &str) {
    let executable = env::current_exe().unwrap();
    let directory = executable.parent().unwrap();
    for (action, text) in Action::sequence() {
        match parent {
            "age-plugin-yubikey" => age(
                directory
                    .parent()
                    .unwrap()
                    .join("libexec/keyveil-plugin-age"),
                action,
                text,
            ),
            "pkcs11-tool" => card(
                directory.join("keyveil-plugin-pkcs11"),
                &["fixture-provider", "false", "0", "6", "8"],
                action,
                text,
            ),
            "yubico-piv-tool" => card(
                directory.join("keyveil-plugin-pkcs11"),
                &["3"],
                action,
                text,
            ),
            _ => panic!("unknown plugin parent"),
        }
        wait_idle();
        println!("KEYVEIL_VM plugin={parent} action={action:?} clean=true");
    }
}

fn age(helper: PathBuf, action: Action, text: &str) {
    let (request, input) = io::pipe().unwrap();
    let (control, mut control_writer) = io::pipe().unwrap();
    let mut child = Process(
        Command::new(helper)
            .arg("pin")
            .stdin(request)
            .stdout(Stdio::piped())
            // The age control channel occupies stderr by contract.
            .stderr(control)
            .spawn()
            .unwrap(),
    );
    exercise(&mut child, action, text);
    if matches!(action, Action::Disconnect) {
        drop(input);
    }
    let mut reply = child.0.stdout.take().unwrap();
    if matches!(action, Action::Submit) {
        let length = text.len();
        let (send, receive) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            let mut frame = vec![0; length + 1];
            let result = reply.read_exact(&mut frame);
            let _ = send.send((reply, frame, result));
        });
        let (pipe, frame, result) = receive.recv_timeout(Duration::from_secs(4)).unwrap();
        reader.join().unwrap();
        result.unwrap();
        reply = pipe;
        assert!(frame[0] as usize == text.len());
        assert!(&frame[1..] == text.as_bytes());
        control_writer.write_all(b"S").unwrap();
    }
    let status = child.wait("age input process");
    assert!(status.success() == matches!(action, Action::Submit));
    let mut extra = Vec::new();
    reply.read_to_end(&mut extra).unwrap();
    assert!(extra.is_empty());
    check_clean(&extra);
}

fn card(helper: PathBuf, arguments: &[&str], action: Action, text: &str) {
    let (mut response, peer) = UnixStream::pair().unwrap();
    response
        .set_read_timeout(Some(Duration::from_secs(3)))
        .unwrap();
    let mut child = Process(
        Command::new(helper)
            .args(arguments)
            .stdin(OwnedFd::from(peer))
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    exercise(&mut child, action, text);
    if matches!(action, Action::Disconnect) {
        response.shutdown(Shutdown::Both).unwrap();
    }
    let status = child.wait("card input process");
    assert!(status.success() == matches!(action, Action::Submit));
    let mut answer = Vec::new();
    response.read_to_end(&mut answer).unwrap();
    if matches!(action, Action::Submit) {
        assert!(answer == text.as_bytes());
    } else {
        assert!(answer.is_empty());
    }
    let mut diagnostic = Vec::new();
    child
        .0
        .stdout
        .take()
        .unwrap()
        .read_to_end(&mut diagnostic)
        .unwrap();
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut diagnostic)
        .unwrap();
    check_clean(&diagnostic);
}
