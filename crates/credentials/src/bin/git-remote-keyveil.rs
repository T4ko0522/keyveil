//! The desktop speaks Git's native pack protocol. Files, configuration and
//! hooks from the local checkout never enter the system service.
use keyveil_credentials::managed::{
    self, DENIED,
    git::{self, Direction, Operation},
};
use std::{
    env,
    io::{self, Read, Write},
    process::ExitCode,
};

fn connect(input: &mut impl Read, output: &mut impl Write) -> io::Result<Direction> {
    // Stop exactly at LF. Git may send pack data on this descriptor next.
    let mut line = Vec::new();
    let mut announced = false;
    loop {
        let mut byte = [0];
        input.read_exact(&mut byte)?;
        if byte[0] != b'\n' {
            if line.len() >= 128 {
                return Err(DENIED.into());
            }
            line.push(byte[0]);
            continue;
        }
        match line.as_slice() {
            b"capabilities" if !announced => {
                output.write_all(b"connect\n\n")?;
                output.flush()?;
                announced = true;
            }
            b"connect git-upload-pack" if announced => return Ok(Direction::Fetch),
            b"connect git-receive-pack" if announced => return Ok(Direction::Push),
            _ => return Err(DENIED.into()),
        }
        line.clear();
    }
}

fn run() -> io::Result<u8> {
    use rustix::process::{Signal, getppid, set_parent_process_death_signal};
    let parent = getppid()
        .filter(|pid| pid.as_raw_nonzero().get() > 1)
        .ok_or(DENIED)?;
    set_parent_process_death_signal(Some(Signal::KILL))?;
    if getppid() != Some(parent) {
        return Err(DENIED.into());
    }
    let mut args = env::args_os().skip(1);
    let _remote = args.next().ok_or(DENIED)?;
    let url = args
        .next()
        .and_then(|s| s.into_string().ok())
        .ok_or(DENIED)?;
    if args.next().is_some() || !git::repository(&url) {
        return Err(DENIED.into());
    }
    // A File avoids the process-wide stdin read-ahead buffer.
    use std::os::fd::AsFd;
    let mut input = std::fs::File::from(io::stdin().as_fd().try_clone_to_owned()?);
    let direction = connect(&mut input, &mut io::stdout())?;
    // The broker writes the successful connect response on stdout only once
    // the registered upstream has supplied the repository.
    managed::Operation::Git(Operation { url, direction })
        .run(&input, &io::stdout(), |_| Err(DENIED.into()))
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => ExitCode::from(code),
        Err(_) => {
            eprintln!("Keyveil: managed Git HTTPS operation unavailable");
            ExitCode::FAILURE
        }
    }
}

#[test]
fn connect_accepts_only_fixed_services_and_leaves_pack_bytes_unread() {
    for (service, direction) in [
        ("git-upload-pack", Direction::Fetch),
        ("git-receive-pack", Direction::Push),
    ] {
        let bytes = format!("capabilities\nconnect {service}\n0000");
        let mut rest = bytes.as_bytes();
        let mut out = Vec::new();
        assert_eq!(connect(&mut rest, &mut out).unwrap(), direction);
        assert_eq!(rest, b"0000");
        assert_eq!(out, b"connect\n\n");
    }
    for bad in [
        "connect git-upload-pack\n",
        "capabilities\nconnect git-archive\n",
        "capabilities\nconnect git-upload-pack other\n",
        "capabilities\noption service other\n",
    ] {
        assert!(connect(&mut bad.as_bytes(), &mut Vec::new()).is_err());
    }
}
