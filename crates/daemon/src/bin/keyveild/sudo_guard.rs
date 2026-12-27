use keyveil_daemon::{Command, Event, Kind};
use std::{io, path::PathBuf};

#[derive(Default)]
pub(super) struct SudoGuard {
    candidate: Option<String>,
    granted: bool,
    directory: Option<PathBuf>,
    permit: Option<PathBuf>,
}

impl SudoGuard {
    pub fn observe(&mut self, command: &Command, event: &Event) -> io::Result<()> {
        if let Command::Request {
            id,
            kind: Kind::AgentSudo,
            ..
        } = command
            && matches!(event, Event::Granted { .. } | Event::Queued)
            && valid_uuid(id)
        {
            self.candidate = Some(id.clone());
        }
        if let Event::Granted { id } = event
            && self.candidate.as_ref() == Some(id)
            && !self.granted
        {
            use std::os::unix::fs::OpenOptionsExt;
            let directory = match &self.directory {
                Some(p) => p.clone(),
                None => super::runtime_dir()?,
            };
            let permit = directory.join(format!("{id}.permit"));
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&permit)?;
            self.permit = Some(permit);
            self.granted = true;
        }
        if matches!(event, Event::Revoked { id } if self.candidate.as_ref() == Some(id)) {
            self.remove_permit()?;
        }
        if let Command::Release { id } = command
            && matches!(event, Event::Idle)
            && self.candidate.as_ref() == Some(id)
        {
            self.remove_permit()?;
            self.candidate = None;
            self.granted = false;
        }
        Ok(())
    }

    fn remove_permit(&mut self) -> io::Result<()> {
        if let Some(path) = &self.permit {
            match std::fs::remove_file(path) {
                Ok(()) => (),
                Err(e) if e.kind() == io::ErrorKind::NotFound => (),
                Err(e) => return Err(e),
            }
            self.permit = None;
        }
        Ok(())
    }

    fn unit(&self) -> Option<String> {
        self.candidate
            .as_ref()
            .filter(|_| self.granted)
            .map(|id| format!("keyveil-sudo-{id}.service"))
    }

    fn cleanup(&mut self, mut stop: impl FnMut(&str), mut pause: impl FnMut()) {
        let _ = self.remove_permit();
        if let Some(unit) = self.unit() {
            // A start request already in flight can create the unit after the first stop.
            for attempt in 0..6 {
                if attempt != 0 {
                    pause();
                }
                stop(&unit);
            }
            self.candidate = None;
        }
    }
}

impl Drop for SudoGuard {
    fn drop(&mut self) {
        use std::{
            process::Stdio,
            thread::sleep,
            time::{Duration, Instant},
        };
        self.cleanup(
            |unit| {
                let Ok(mut child) = keyveil_core::host::Program::Systemctl
                    .command()
                    .args(["--user", "stop", unit])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                else {
                    return;
                };
                let start = Instant::now();
                loop {
                    match child.try_wait() {
                        Ok(Some(_)) => break,
                        Ok(None) if start.elapsed() < Duration::from_secs(3) => {
                            sleep(Duration::from_millis(10))
                        }
                        _ => {
                            let _ = child.kill();
                            let _ = child.wait();
                            break;
                        }
                    }
                }
            },
            || sleep(Duration::from_millis(100)),
        );
    }
}

pub(super) fn valid_uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn test_guard() -> SudoGuard {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        let sequence = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("keyveil-guard-{}-{sequence}", std::process::id()));
        std::fs::create_dir(&path).unwrap();
        SudoGuard {
            directory: Some(path),
            candidate: None,
            granted: false,
            permit: None,
        }
    }
    const ID: &str = "8c3c8707-a058-4917-973d-6c847a63b74d";
    fn request(kind: Kind, id: &str) -> Command {
        Command::Request {
            id: id.into(),
            kind,
            deadline_ms: 100,
        }
    }
    #[test]
    fn generated_ids_are_distinct_and_accepted_by_the_permit_guard() {
        let first = keyveil_daemon::new_request_id().unwrap();
        let second = keyveil_daemon::new_request_id().unwrap();
        assert_ne!(first, second);
        assert!(valid_uuid(&first) && valid_uuid(&second));
        assert_eq!(first.as_bytes()[14], b'4');
        assert!(matches!(first.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
    }
    #[test]
    fn permit_is_private_created_once_and_removed_before_stop() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("keyveil-permit-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut guard = SudoGuard {
            directory: Some(dir.clone()),
            candidate: None,
            granted: false,
            permit: None,
        };
        guard
            .observe(
                &request(Kind::AgentSudo, ID),
                &Event::Granted { id: ID.into() },
            )
            .unwrap();
        let permit = dir.join(format!("{ID}.permit"));
        assert_eq!(
            std::fs::metadata(&permit).unwrap().permissions().mode() & 0o777,
            0o600
        );
        guard
            .observe(&Command::Poll, &Event::Granted { id: ID.into() })
            .unwrap();
        guard.cleanup(|_| assert!(!permit.exists()), || {});
        std::fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn stops_only_a_granted_agent_request_without_successful_release() {
        let mut guard = test_guard();
        guard
            .observe(&request(Kind::AgentSudo, ID), &Event::Queued)
            .unwrap();
        assert_eq!(guard.unit(), None);
        guard
            .observe(&Command::Poll, &Event::Granted { id: ID.into() })
            .unwrap();
        assert_eq!(guard.unit(), Some(format!("keyveil-sudo-{ID}.service")));
        guard
            .observe(&Command::Release { id: ID.into() }, &Event::Rejected)
            .unwrap();
        assert!(guard.unit().is_some());
        guard
            .observe(&Command::Release { id: ID.into() }, &Event::Idle)
            .unwrap();
        assert_eq!(guard.unit(), None);
    }
    #[test]
    fn nonlocal_requests_and_invalid_ids_never_select_a_service() {
        for (kind, id) in [
            (Kind::Notification, ID),
            (Kind::SshSudo, ID),
            (Kind::AgentSudo, "../other"),
            (Kind::AgentSudo, "*.service"),
        ] {
            let mut guard = test_guard();
            guard
                .observe(&request(kind, id), &Event::Granted { id: id.into() })
                .unwrap();
            assert_eq!(guard.unit(), None);
        }
    }
    #[test]
    fn revocation_removes_the_permit_and_cannot_grant_it_again() {
        let mut guard = test_guard();
        guard
            .observe(
                &request(Kind::AgentSudo, ID),
                &Event::Granted { id: ID.into() },
            )
            .unwrap();
        let permit = guard.permit.clone().unwrap();
        guard
            .observe(&Command::Poll, &Event::Revoked { id: ID.into() })
            .unwrap();
        assert!(!permit.exists());
        guard
            .observe(&Command::Poll, &Event::Granted { id: ID.into() })
            .unwrap();
        assert!(!permit.exists());
        guard.cleanup(|_| {}, || {});
    }
    #[test]
    fn existing_permit_rejects_grant_without_removing_the_existing_file() {
        let mut guard = test_guard();
        let path = guard
            .directory
            .as_ref()
            .unwrap()
            .join(format!("{ID}.permit"));
        std::fs::write(&path, b"existing").unwrap();
        assert!(
            guard
                .observe(
                    &request(Kind::AgentSudo, ID),
                    &Event::Granted { id: ID.into() }
                )
                .is_err()
        );
        assert!(!guard.granted);
        assert_eq!(std::fs::read(&path).unwrap(), b"existing");
        std::fs::remove_file(path).unwrap();
    }
    #[test]
    fn disconnect_retries_the_same_unit_to_cover_delayed_creation() {
        let mut guard = test_guard();
        guard
            .observe(
                &request(Kind::AgentSudo, ID),
                &Event::Granted { id: ID.into() },
            )
            .unwrap();
        let mut stopped = Vec::new();
        guard.cleanup(|unit| stopped.push(unit.to_owned()), || {});
        assert_eq!(stopped, vec![format!("keyveil-sudo-{ID}.service"); 6]);
    }
}
