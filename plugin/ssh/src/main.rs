use std::{
    env,
    ffi::OsString,
    io::{self, IsTerminal},
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::Path,
    process::{Command, ExitCode, Stdio},
};

// Only intercept interactive logins whose arguments the managed client supports.
// A remote command, custom identity, tunnel or config remains ordinary OpenSSH.
fn shell_login(args: &[OsString]) -> bool {
    let Some((host, options)) = args.split_last() else {
        return false;
    };
    if host.is_empty() || host.as_bytes().starts_with(b"-") {
        return false;
    }
    let mut options = options.iter();
    while let Some(opt) = options.next() {
        match opt.as_bytes() {
            b"--" => return options.len() == 0,
            b"-t" => (),
            b"-p" | b"-l" if options.next().is_some() => (),
            _ => return false,
        }
    }
    true
}

// Let OpenSSH resolve Host, Match and Include. Never print the config or
// enable local commands if an existing one might be deliberately disabled.
fn eligible(ssh: &Path, args: &[OsString]) -> bool {
    let Ok(config) = Command::new(ssh)
        .arg("-G")
        .args(args)
        // OpenSSH aborts the probe if Match exec needs a shell. Run such
        // configurations once, with the user's actual shell, via plain ssh.
        .env("SHELL", "/dev/null")
        .stderr(Stdio::null())
        .output()
    else {
        return false;
    };
    let lines = config.stdout.split(|&byte| byte == b'\n');
    config.status.success()
        && [
            b"batchmode no".as_slice(),
            b"sessiontype default",
            b"stdinnull no",
            b"forkafterauthentication no",
        ]
        .iter()
        .all(|required| lines.clone().any(|line| line == *required))
        && !lines.clone().any(|line| {
            line.starts_with(b"localcommand ")
                || line.starts_with(b"remotecommand ")
                || line == b"requesttty false"
        })
}

fn interactive() -> bool {
    io::stdin().is_terminal()
        && io::stdout().is_terminal()
        && io::stderr().is_terminal()
        && env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty())
        && env::var_os("SSH_ASKPASS_REQUIRE")
            .is_none_or(|mode| !mode.as_bytes().eq_ignore_ascii_case(b"never"))
}

fn launch(
    ssh: &Path,
    wrapper: &Path,
    args: &[OsString],
    interactive: impl FnOnce() -> bool,
) -> Command {
    let mut cmd = if shell_login(args) && interactive() && eligible(ssh, args) {
        Command::new(wrapper)
    } else {
        Command::new(ssh)
    };
    cmd.args(args);
    cmd
}

fn main() -> ExitCode {
    let ssh = Path::new(option_env!("KEYVEIL_SSH_PROGRAM").unwrap_or_default());
    let wrapper = match option_env!("KEYVEIL_SSH_WRAPPER") {
        Some(path) => Path::new(path).to_owned(),
        // AppImage mounts usr/libexec/keyveil/plugins/ssh/bin/ssh at a temporary location.
        None => {
            let Ok(exe) = env::current_exe() else {
                return ExitCode::FAILURE;
            };
            let Some(prefix) = exe.ancestors().nth(6) else {
                return ExitCode::FAILURE;
            };
            prefix.join("bin/keyveil-ssh")
        }
    };
    if !ssh.is_absolute() || !wrapper.is_absolute() {
        eprintln!("ssh: missing packaged OpenSSH or Keyveil path");
        return ExitCode::FAILURE;
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    let error = launch(ssh, &wrapper, &args, interactive).exec();
    eprintln!("ssh: {error}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests;
