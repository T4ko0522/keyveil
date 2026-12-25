//! Exercise the installed command shape, including exec, with no SSH server.
use std::{
    env, fs,
    os::unix::{fs::symlink, net::UnixListener},
    path::Path,
    process::{Command, ExitCode, Stdio},
};

fn main() -> ExitCode {
    // Two stand-ins for the packaged paths. Only the login via Keyveil should
    // see an override of the caller's SSH program.
    let bin = env::args_os().next().unwrap();
    let name = Path::new(&bin).file_name().unwrap();
    if name == "openssh" || name == "keyveil-ssh" {
        if env::args().nth(1).as_deref() == Some("-G") {
            assert_eq!(name, "openssh");
            println!(
                "batchmode no\nsessiontype default\nstdinnull no\nforkafterauthentication no\nrequesttty auto"
            );
            return ExitCode::SUCCESS;
        }
        assert!(env::args().skip(1).eq(["-i", "a key", "user@host"]));
        let original = env::var_os("KEYVEIL_SSH_PROGRAM").unwrap();
        if name == "openssh" {
            assert_eq!(original, "ssh");
            return 17.into();
        }
        assert_eq!(
            Path::new(&original),
            Path::new(&bin).with_file_name("openssh")
        );
        return 23.into();
    }

    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let ssh = dir.join("openssh");
    let wrapper = dir.join("keyveil-ssh");
    for binary in [&ssh, &wrapper] {
        symlink(env::current_exe().unwrap(), binary).unwrap();
    }
    let build = Command::new("rustc")
        .args(["--edition=2024", "src/main.rs", "-o"])
        .arg(dir.join("ssh"))
        .env("KEYVEIL_SSH_PROGRAM", ssh)
        .env("KEYVEIL_SSH_WRAPPER", wrapper)
        .status()
        .unwrap();
    assert!(build.success());
    let tty = fs::File::options()
        .read(true)
        .write(true)
        .open("/dev/ptmx")
        .unwrap();
    let login = || {
        let mut cmd = Command::new("ssh");
        cmd.env_clear()
            .env("PATH", dir)
            .env("XDG_RUNTIME_DIR", dir)
            .env("WAYLAND_DISPLAY", "test")
            .env("KEYVEIL_SSH_PROGRAM", "ssh")
            .args(["-i", "a key", "user@host"])
            .stdin(tty.try_clone().unwrap())
            .stdout(tty.try_clone().unwrap())
            .stderr(tty.try_clone().unwrap());
        cmd
    };
    fs::create_dir(dir.join("keyveil")).unwrap();
    let listener = UnixListener::bind(dir.join("keyveil/daemon.sock")).unwrap();
    assert_eq!(login().status().unwrap().code(), Some(23));
    assert_eq!(
        login().stdin(Stdio::null()).status().unwrap().code(),
        Some(17)
    );
    assert_eq!(
        login().stdout(Stdio::piped()).status().unwrap().code(),
        Some(17)
    );
    assert_eq!(
        login()
            .env_remove("WAYLAND_DISPLAY")
            .status()
            .unwrap()
            .code(),
        Some(17)
    );
    assert_eq!(
        login()
            .env("SSH_ASKPASS_REQUIRE", "never")
            .status()
            .unwrap()
            .code(),
        Some(17)
    );
    drop(listener);
    assert_eq!(
        login().status().unwrap().code(),
        Some(17),
        "stale daemon socket"
    );
    ExitCode::SUCCESS
}
