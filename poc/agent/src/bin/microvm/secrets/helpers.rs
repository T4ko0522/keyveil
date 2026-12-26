//! One process per AskPass request. Pinentry keeps the same Assuan connection
//! until the response channel is closed.
use super::{Action, Process, SW, check_clean, exercise, wait_idle};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Command, Stdio},
    time::Duration,
};

pub(super) fn askpass() {
    for name in [
        "keyveil-ssh-askpass",
        "keyveil-git-askpass",
        "keyveil-sudo-askpass",
    ] {
        println!("KEYVEIL_INPUT helper={name}");
        for (action, text) in Action::sequence() {
            let mut child = Process(
                Command::new(format!("{SW}/{name}"))
                    .arg("Password:")
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped())
                    .spawn()
                    .unwrap(),
            );
            exercise(&mut child, action, text);
            if action == Action::Disconnect {
                drop(child.0.stdout.take());
            }
            let result = child.wait(name);
            let mut reply = Vec::new();
            if let Some(mut output) = child.0.stdout.take() {
                output.read_to_end(&mut reply).unwrap();
            }
            if action == Action::Submit {
                assert!(
                    result.success() && reply == format!("{text}\n").as_bytes(),
                    "AskPass returned an unexpected answer"
                );
            } else {
                assert!(
                    !result.success() && reply.is_empty(),
                    "AskPass answered after withdrawal"
                );
            }
            diagnostics(&mut child);
            wait_idle();
        }
    }
}

pub(super) fn pinentry() {
    println!("KEYVEIL_INPUT helper=keyveil-pinentry");
    let key = super::keyboard();
    let mut session = None;
    for (action, text) in Action::sequence() {
        let pin = session.get_or_insert_with(Pinentry::start);
        pin.send("GETPIN");
        super::wait_interaction(&mut pin.child);
        super::type_input(action, text, &key);
        match action {
            Action::Submit => {
                pin.expect(&format!("D {text}"));
                pin.expect("OK");
            }
            Action::Cancel | Action::Lock => pin.expect("ERR 83886179 canceled"),
            Action::Disconnect => {
                let Pinentry { mut child, reply } = session.take().unwrap();
                drop(reply);
                assert!(!child.wait("disconnected Pinentry").success());
                diagnostics(&mut child);
            }
        }
        wait_idle();
    }
    let mut pin = session.unwrap();
    pin.send("BYE");
    pin.expect("OK");
    assert!(pin.child.wait("Pinentry").success());
    let mut extra = Vec::new();
    pin.reply.read_to_end(&mut extra).unwrap();
    assert!(extra.is_empty(), "unexpected trailing Assuan data");
    diagnostics(&mut pin.child);
}

fn diagnostics(child: &mut Process) {
    let mut bytes = Vec::new();
    child
        .0
        .stderr
        .take()
        .unwrap()
        .read_to_end(&mut bytes)
        .unwrap();
    check_clean(&bytes);
}

struct Pinentry {
    child: Process,
    reply: BufReader<UnixStream>,
}

impl Pinentry {
    fn start() -> Self {
        let (read, write) = UnixStream::pair().unwrap();
        read.set_read_timeout(Some(Duration::from_secs(8))).unwrap();
        let child = Process(
            Command::new(format!("{SW}/keyveil-pinentry"))
                .stdin(Stdio::piped())
                .stdout(OwnedFd::from(write))
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let mut session = Self {
            child,
            reply: BufReader::new(read),
        };
        session.expect("OK ready");
        session
    }
    fn send(&mut self, line: &str) {
        writeln!(self.child.0.stdin.as_mut().unwrap(), "{line}").unwrap();
    }
    fn expect(&mut self, expected: &str) {
        let mut line = String::new();
        self.reply.read_line(&mut line).unwrap();
        assert!(
            line.strip_suffix('\n') == Some(expected),
            "unexpected Assuan response"
        );
    }
}
