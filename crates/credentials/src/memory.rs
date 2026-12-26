//! Process-wide restrictions for dedicated credential adapters only.
use std::{fs::File, io, os::fd::AsFd};

/// Call before accepting requests or starting workers. Never use on a CLI
/// whose exe and cwd must remain observable by the execution service.
pub fn protect() -> io::Result<()> {
    use rustix::process::{DumpableBehavior, Resource, Rlimit, set_dumpable_behavior, setrlimit};
    set_dumpable_behavior(DumpableBehavior::NotDumpable)?;
    setrlimit(
        Resource::Core,
        Rlimit {
            current: Some(0),
            maximum: Some(0),
        },
    )?;
    Ok(())
}

/// Avoid retaining the response in the process-global stdout line buffer.
pub fn response_file() -> io::Result<File> {
    io::stdout().as_fd().try_clone_to_owned().map(File::from)
}

/// Borrow a NUL-terminated cookie or response for one synchronous Polkit
/// call. Allocate the terminator up front so the copy never has to grow.
pub fn with_polkit_value<T>(value: &str, call: impl FnOnce(&std::ffi::CStr) -> T) -> Option<T> {
    if value.contains(['\n', '\r', '\0']) {
        return None;
    }
    let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(value.len() + 1));
    bytes.extend_from_slice(value.as_bytes());
    bytes.push(0);
    Some(call(std::ffi::CStr::from_bytes_with_nul(&bytes).ok()?))
}

#[cfg(test)]
mod tests {
    #[test]
    fn protected_helper_hides_its_executable_but_can_still_verify_the_caller() {
        use std::{
            io::{Read, Write},
            os::{fd::OwnedFd, unix::net::UnixStream},
            process::{Command, Stdio},
        };
        const CHILD: &str = "KEYVEIL_PROTECTED_PEER_TEST";
        if std::env::var_os(CHILD).is_some() {
            let exe = std::env::current_exe().unwrap();
            let parent = format!("/proc/{}/exe", unsafe { libc::getppid() });
            let mut reply = super::response_file().unwrap();
            let mut proceed = [0];
            reply.write_all(&[1]).unwrap();
            std::io::stdin().read_exact(&mut proceed).unwrap();
            super::protect().unwrap();
            assert_eq!(std::fs::read_link(parent).unwrap(), exe);
            reply.write_all(&[2]).unwrap();
            std::io::stdin().read_exact(&mut proceed).unwrap();
            return;
        }
        // The access assertion applies to an ordinary same-UID caller.
        // A privileged test runner may retain CAP_SYS_PTRACE.
        let status = std::fs::read_to_string("/proc/self/status").unwrap();
        let caps = status
            .lines()
            .find_map(|s| s.strip_prefix("CapEff:"))
            .unwrap();
        const CAP_SYS_PTRACE: u64 = 1 << 19;
        let privileged = u64::from_str_radix(caps.trim(), 16).unwrap() & CAP_SYS_PTRACE != 0;
        let (mut reply, output) = UnixStream::pair().unwrap();
        reply
            .set_read_timeout(Some(std::time::Duration::from_secs(3)))
            .unwrap();
        let exe = std::env::current_exe().unwrap();
        let mut child = Command::new(&exe)
            .arg("protected_helper_hides_its_executable_but_can_still_verify_the_caller")
            .env(CHILD, "1")
            .stdin(Stdio::piped())
            .stdout(OwnedFd::from(output))
            .spawn()
            .unwrap();
        let path = format!("/proc/{}/exe", child.id());
        let mut proceed = child.stdin.take().unwrap();
        // libtest also writes its own status lines to stdout.
        let mut wait_for = |marker| {
            let mut byte = [0];
            loop {
                reply.read_exact(&mut byte).unwrap();
                if byte[0] == marker {
                    break;
                }
            }
        };
        wait_for(1);
        assert_eq!(std::fs::read_link(&path).unwrap(), exe);
        proceed.write_all(b"1").unwrap();
        wait_for(2);
        if !privileged {
            assert_eq!(
                std::fs::read_link(&path).unwrap_err().kind(),
                std::io::ErrorKind::PermissionDenied
            );
        }
        proceed.write_all(b"2").unwrap();
        assert!(child.wait().unwrap().success());
    }

    #[test]
    fn hardening_is_local_to_the_secret_process() {
        const CHILD: &str = "KEYVEIL_HARDENING_TEST_CHILD";
        if std::env::var_os(CHILD).is_none() {
            let child = std::process::Command::new(std::env::current_exe().unwrap())
                .env(CHILD, "1")
                .arg("hardening_is_local_to_the_secret_process")
                .status()
                .unwrap();
            assert!(child.success());
            return;
        }
        let peer = format!("/proc/{}/exe", unsafe { libc::getppid() });
        let before = std::fs::read_link(&peer).unwrap();
        super::protect().unwrap();
        super::protect().unwrap();
        assert_eq!(unsafe { libc::prctl(libc::PR_GET_DUMPABLE) }, 0);
        let mut limit = libc::rlimit {
            rlim_cur: 1,
            rlim_max: 1,
        };
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_CORE, &mut limit) }, 0);
        assert_eq!((limit.rlim_cur, limit.rlim_max), (0, 0));
        assert_eq!(std::fs::read_link(peer).unwrap(), before);
    }
}
