use rune_edit::SecretString;
use std::{
    env, fs,
    io::{self, Write},
    process::{Command, ExitCode},
};

#[path = "../bridge.rs"]
mod keyveil;

// The same Rust fixture plays both processes, without a test harness
// writing its own progress messages to the PIN response pipe.
fn main() -> ExitCode {
    let role = env::var_os("KEYVEIL_AGE_TEST_CASE");
    let arg = role.as_ref().and_then(|_| env::args().nth(1));
    match arg.as_deref() {
        Some("--age-plugin=identity-v1") => {
            assert!(keyveil::identity());
            let result = keyveil::pin();
            if role.as_deref() == Some("cancel".as_ref()) {
                assert!(result.is_none());
            } else {
                assert!(result.unwrap().ct_eq_str("012345"));
                let notice = keyveil::touch().unwrap();
                drop(notice);
                assert!(std::path::Path::new("closed").exists());
            }
        }
        Some("touch") => {
            use rustix::event::{PollFd, PollFlags, Timespec, poll};
            let pipe_writer = io::stdout();
            let mut pipe = [PollFd::new(&pipe_writer, PollFlags::empty())];
            let timeout = Timespec {
                tv_sec: 5,
                tv_nsec: 0,
            };
            assert_eq!(poll(&mut pipe, Some(&timeout)).unwrap(), 1);
            assert!(pipe[0].revents().contains(PollFlags::ERR));
            fs::write("closed", b"").unwrap();
        }
        Some("pin") => {
            io::stdout().write_all(b"012345").unwrap();
            if role.as_deref() == Some("cancel".as_ref()) {
                return ExitCode::FAILURE;
            }
        }
        None => {
            assert!(!keyveil::identity());
            let dir = tempfile::tempdir().unwrap();
            let parent = dir.path().join("bin/age-plugin-yubikey");
            let child = dir.path().join("libexec/keyveil-plugin-age");
            for exe in [&parent, &child] {
                fs::create_dir(exe.parent().unwrap()).unwrap();
                fs::copy(env::current_exe().unwrap(), exe).unwrap();
            }
            for case in ["submit", "cancel"] {
                let result = Command::new(&parent)
                    .env("KEYVEIL_AGE_TEST_CASE", case)
                    .current_dir(dir.path())
                    .arg("--age-plugin=identity-v1")
                    .output()
                    .unwrap();
                assert!(
                    result.status.success(),
                    "{}",
                    String::from_utf8_lossy(&result.stderr)
                );
                assert!(result.stdout.is_empty());
            }
        }
        _ => panic!("unexpected invocation"),
    }
    ExitCode::SUCCESS
}
