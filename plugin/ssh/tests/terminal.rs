//! Exercise the installed command shape, including exec, with no SSH server.
use std::{
    env, fs,
    os::unix::{fs::symlink, net::UnixListener},
    path::Path,
    process::{Command, ExitCode, Stdio},
};

fn main() -> ExitCode {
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
        assert!(env::args().skip(1).eq(["-p", "22", "user@host"]));
        assert_eq!(env::var_os("KEYVEIL_SSH_PROGRAM").unwrap(), "ssh");
        return if name == "openssh" {
            17.into()
        } else {
            23.into()
        };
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
            .args(["-p", "22", "user@host"])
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
        Some(23),
        "a stale daemon socket must not downgrade a managed login"
    );
    ExitCode::SUCCESS
}
