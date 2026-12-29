use super::{Child, authority::Process};
use keyveil_credentials::managed::{DENIED, Event, gpg::Operation, wire};
use std::{
    io::{self, BufRead, BufReader, Read},
    os::{fd::AsRawFd, unix::net::UnixStream},
    process::{Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
};

const GPG: &str = match option_env!("KEYVEIL_GPG_PROGRAM") {
    Some(p) => p,
    None => "/usr/bin/gpg",
};
const HOME: &str = "/var/lib/keyveil-gpg";

pub(super) struct Agent {
    issuer: Process,
    pinentry: Option<Process>,
    statuses: Receiver<io::Result<Record>>,
    done: bool,
}

enum Record {
    Pinentry(u32),
    Progress(String),
    Done,
}

fn process() -> Command {
    let mut gpg = Command::new(GPG);
    gpg.env_clear()
        .env("HOME", HOME)
        .args([
            "--no-options",
            "--homedir",
            HOME,
            "--no-tty",
            "--batch",
            "--no-autostart",
            "--pinentry-mode",
            "ask",
            "--no-auto-key-retrieve",
            "--auto-key-locate",
            "local",
        ])
        .current_dir(HOME)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    gpg
}

fn parse(line: &str) -> io::Result<Option<Record>> {
    let Some(status) = line.strip_prefix("[GNUPG:] ") else {
        return Ok(None);
    };
    if let Some(rest) = status.strip_prefix("PINENTRY_LAUNCHED ") {
        let pid = rest
            .split_ascii_whitespace()
            .next()
            .ok_or(DENIED)?
            .parse::<u32>()
            .map_err(|_| DENIED)?;
        return Ok(Some(Record::Pinentry(pid)));
    }
    if status.starts_with("BEGIN_SIGNING ") || status.starts_with("SIG_CREATED ") {
        return Ok(Some(Record::Progress(line.to_string())));
    }
    Ok(None)
}

fn observe(input: io::PipeReader, tx: &mpsc::SyncSender<io::Result<Record>>) -> io::Result<()> {
    let mut reader = BufReader::new(input);
    loop {
        let mut line = String::new();
        if reader.by_ref().take(4096).read_line(&mut line)? == 0 {
            return Ok(());
        }
        if !line.ends_with('\n') {
            return Err(DENIED.into());
        }
        if let Some(record) = parse(&line)? {
            tx.send(Ok(record)).map_err(|_| DENIED)?;
        }
    }
}

impl Agent {
    pub(super) fn start(
        op: Operation,
        input: Stdio,
        output: Stdio,
        active: impl Fn() -> bool,
        guard: &keyveil_daemon::logind::DisplaySession,
    ) -> io::Result<(Self, Child)> {
        op.validate()?;
        let issuer = Process::service("keyveil-gpg-agent.service")?;
        let mut gpg = process();
        match op {
            Operation::Sign {
                key,
                armor,
                detached,
            } => {
                if armor && detached && key.is_some() {
                    // Discover newly inserted cards without consuming Git's stdin.
                    let mut card = Child(process().arg("--card-status").spawn()?);
                    while card.0.try_wait()?.is_none() {
                        if !active() || !issuer.live() {
                            return Err(DENIED.into());
                        }
                        thread::sleep(std::time::Duration::from_millis(20));
                    }
                }
                if let Some(key) = key {
                    gpg.arg("--local-user").arg(key);
                }
                if armor {
                    gpg.arg("--armor");
                }
                gpg.arg(if detached { "--detach-sign" } else { "--sign" });
            }
            Operation::Decrypt => {
                gpg.arg("--decrypt");
            }
        }
        let (reader, writer) = io::pipe()?;
        let fd = writer.as_raw_fd();
        if !guard.revalidate() || !active() || !issuer.live() {
            return Err(DENIED.into());
        }
        gpg.arg(format!("--status-fd={fd}"))
            .args(["--output", "-"])
            .stdin(input)
            .stdout(output);
        let child = super::spawn(gpg, writer)?;
        let (tx, statuses) = mpsc::sync_channel(16);
        thread::Builder::new()
            .name("gpg-status".into())
            .spawn(move || {
                let result = observe(reader, &tx);
                let _ = tx.send(result.map(|()| Record::Done));
            })?;
        Ok((
            Self {
                issuer,
                pinentry: None,
                statuses,
                done: false,
            },
            child,
        ))
    }

    pub(super) fn update(&mut self, caller: &mut UnixStream, finished: bool) -> io::Result<()> {
        use std::time::Duration;
        if self.done {
            return Ok(());
        }
        loop {
            let record = if finished {
                self.statuses
                    .recv_timeout(Duration::from_secs(1))
                    .map_err(|_| DENIED)??
            } else {
                match self.statuses.try_recv() {
                    Ok(record) => record?,
                    Err(_) => return Ok(()),
                }
            };
            match record {
                Record::Pinentry(pid) => self.pinentry = Some(Process::new(pid)?),
                Record::Progress(line) => wire::send(
                    caller,
                    &Event::Status(keyveil_credentials::managed::Progress::Gpg(line)),
                )?,
                Record::Done => {
                    self.done = true;
                    return Ok(());
                }
            }
        }
    }

    pub(super) fn live(&self) -> bool {
        self.issuer.live()
    }
    pub(super) fn authorized(&self, stream: &UnixStream) -> bool {
        self.pinentry.as_ref().is_some_and(|p| p.matches(stream))
            && self.issuer.issued(stream).unwrap_or(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn agent_metadata_cannot_replace_a_launch_status() {
        for text in [
            "OPTION owner=7",
            "PINENTRY_LAUNCHED 7",
            "diagnostic [GNUPG:] PINENTRY_LAUNCHED 7",
        ] {
            assert!(parse(text).unwrap().is_none());
        }
        assert!(matches!(
            parse("[GNUPG:] PINENTRY_LAUNCHED 42 tty").unwrap(),
            Some(Record::Pinentry(42))
        ));
        assert!(parse("[GNUPG:] PINENTRY_LAUNCHED invalid").is_err());
    }
}
