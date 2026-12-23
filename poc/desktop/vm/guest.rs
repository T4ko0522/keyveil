//! Runs only inside the disposable VM. Passwords below are fixture values.
use std::{
    fs::File,
    io::{Read, Write},
    os::fd::{FromRawFd, RawFd},
    process::Command,
    time::{Duration, Instant},
};
unsafe extern "C" {
    fn openpty(
        master: *mut RawFd,
        slave: *mut RawFd,
        name: *mut u8,
        term: *const u8,
        win: *const u8,
    ) -> i32;
    fn fork() -> i32;
    fn setsid() -> i32;
    fn ioctl(fd: i32, request: usize, ...) -> i32;
    fn dup2(old: i32, new: i32) -> i32;
    fn close(fd: i32) -> i32;
    fn pipe(fds: *mut i32) -> i32;
    fn setgroups(size: usize, groups: *const u32) -> i32;
    fn setgid(gid: u32) -> i32;
    fn setuid(uid: u32) -> i32;
    fn fcntl(fd: i32, command: i32, ...) -> i32;
    fn waitpid(pid: i32, status: *mut i32, options: i32) -> i32;
    fn kill(pid: i32, signal: i32) -> i32;
    fn _exit(status: i32) -> !;
}
fn authenticate(uid: u32, answer: &[u8], success: bool) {
    let (mut master, mut slave) = (0, 0);
    unsafe {
        assert_eq!(
            openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null()
            ),
            0
        );
    }
    let pid = unsafe { fork() };
    assert!(pid >= 0);
    if pid == 0 {
        unsafe {
            close(master);
            assert!(setsid() >= 0);
            assert_eq!(ioctl(slave, 0x540e_usize, 0), 0); // TIOCSCTTY
            for fd in 0..3 {
                assert_eq!(dup2(slave, fd), fd);
            }
            close(slave);
            assert_eq!(setgroups(0, std::ptr::null()), 0);
            assert_eq!(setgid(uid), 0);
            assert_eq!(setuid(uid), 0);
        }
        let mut ready = [0, 0];
        unsafe {
            assert_eq!(pipe(ready.as_mut_ptr()), 0);
        }
        let mut agent = Command::new(std::env::var("KEYVEIL_VM_AGENT_PROGRAM").unwrap())
            .arg(format!("--process={}", std::process::id()))
            .arg(format!("--notify-fd={}", ready[1]))
            .spawn()
            .unwrap();
        unsafe {
            close(ready[1]);
        }
        let mut ready_reader = unsafe { File::from_raw_fd(ready[0]) };
        let mut byte = [0];
        assert_eq!(ready_reader.read(&mut byte).unwrap(), 0);
        let result = Command::new("/run/wrappers/bin/pkexec")
            .arg("--disable-internal-agent")
            .arg(std::env::var("KEYVEIL_VM_ID_PROGRAM").unwrap())
            .arg("-u")
            .output()
            .unwrap();
        let _ = agent.kill();
        let _ = agent.wait();
        assert_eq!(result.status.code(), Some(if success { 0 } else { 127 }));
        assert_eq!(
            result.stdout,
            if success {
                b"0\n".as_slice()
            } else {
                b"".as_slice()
            }
        );
        unsafe {
            _exit(0);
        }
    }
    unsafe {
        close(slave);
        assert_eq!(fcntl(master, 4, 0x800), 0);
    } // F_SETFL, O_NONBLOCK
    let mut tty = unsafe { File::from_raw_fd(master) };
    let mut output = Vec::new();
    let mut answered = false;
    let started = Instant::now();
    let mut status = 0;
    loop {
        let mut buffer = [0; 4096];
        if let Ok(n) = tty.read(&mut buffer) {
            output.extend_from_slice(&buffer[..n]);
        }
        if !answered && output.windows(9).any(|s| s == b"Password:") {
            tty.write_all(answer).unwrap();
            answered = true;
        }
        if unsafe { waitpid(pid, &mut status, 1) } == pid {
            break;
        }
        if started.elapsed() > Duration::from_secs(20) {
            unsafe {
                kill(pid, 9);
                waitpid(pid, &mut status, 0);
            }
            panic!("authentication timed out for fixture UID {uid}");
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let mut buffer = [0; 4096];
    if let Ok(n) = tty.read(&mut buffer) {
        output.extend_from_slice(&buffer[..n]);
    }
    assert!(answered, "no PAM prompt for UID {uid}");
    assert_eq!(status, 0, "pkexec verification failed for UID {uid}");
    println!("KEYVEIL_VM uid={uid} authenticated={success} helper_pam=true");
}
fn main() {
    authenticate(1001, b"fixture-two\n", false);
    authenticate(1001, b"fixture-one\n", true);
    authenticate(1002, b"fixture-two\n", true);
    println!("KEYVEIL_VM_SUCCESS");
}
