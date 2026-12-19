//! A private controlling terminal for authentication conversation messages.
use std::{fs::File, io};

pub fn attach() -> io::Result<(File, File)> {
    use std::{
        ffi::CStr,
        os::fd::{AsRawFd, FromRawFd},
    };
    // A session leader must have no controlling terminal before acquiring this one.
    if unsafe { libc::getsid(0) } != unsafe { libc::getpid() } {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let tty = unsafe {
        libc::open(
            c"/dev/tty".as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
        )
    };
    if tty >= 0 {
        drop(unsafe { File::from_raw_fd(tty) });
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    let error = io::Error::last_os_error();
    if error.raw_os_error() != Some(libc::ENXIO) {
        return Err(error);
    }
    let fd = unsafe { libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let master = unsafe { File::from_raw_fd(fd) };
    if unsafe { libc::grantpt(fd) } != 0 || unsafe { libc::unlockpt(fd) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut name = [0 as libc::c_char; 128];
    let result = unsafe { libc::ptsname_r(fd, name.as_mut_ptr(), name.len()) };
    if result != 0 {
        return Err(io::Error::from_raw_os_error(result));
    }
    let path = unsafe { CStr::from_ptr(name.as_ptr()) };
    let fd = unsafe {
        libc::open(
            path.as_ptr(),
            libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    let slave = unsafe { File::from_raw_fd(fd) };
    // Zero refuses to steal a terminal belonging to another session.
    if unsafe { libc::ioctl(slave.as_raw_fd(), libc::TIOCSCTTY, 0) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((master, slave))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        os::fd::AsRawFd,
        process::Command,
    };
    const CHILD: &str = "KEYVEIL_TERMINAL_TEST_CHILD";

    #[test]
    fn conversation_uses_private_terminal_and_preserves_standard_streams() {
        if std::env::var_os(CHILD).is_some() {
            assert!(unsafe { libc::setsid() } >= 0);
            // Closing the last master sends SIGHUP to this test session.
            unsafe {
                libc::signal(libc::SIGHUP, libc::SIG_IGN);
            }
            let (mut master, slave) = attach().unwrap();
            assert_ne!(
                unsafe { libc::fcntl(slave.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC,
                0
            );
            assert_ne!(
                unsafe { libc::fcntl(master.as_raw_fd(), libc::F_GETFD) } & libc::FD_CLOEXEC,
                0
            );
            let mut tty = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open("/dev/tty")
                .unwrap();
            assert_eq!(unsafe { libc::tcgetsid(tty.as_raw_fd()) }, unsafe {
                libc::getsid(0)
            });
            let mut message = String::new();
            for _ in 0..2 {
                assert!(
                    attach().is_err(),
                    "must not replace an existing controlling terminal"
                );
                tty.write_all(b"authentication cue\n").unwrap();
                let mut bytes = [0; 128];
                let n = master.read(&mut bytes).unwrap();
                message.push_str(std::str::from_utf8(&bytes[..n]).unwrap());
            }
            assert_eq!(message, "authentication cue\r\nauthentication cue\r\n");
            println!("command output");
            eprintln!("command error");
            return;
        }
        let output=Command::new(std::env::current_exe().unwrap())
            .args(["--exact","terminal::tests::conversation_uses_private_terminal_and_preserves_standard_streams","--nocapture"])
            .env(CHILD,"1").output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stdout.contains("command output"));
        assert!(stderr.contains("command error"));
        assert!(!stdout.contains("authentication cue"));
        assert!(!stderr.contains("authentication cue"));
    }
}
