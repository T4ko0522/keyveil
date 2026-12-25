use std::{
    env,
    ffi::{OsStr, OsString},
    io::{self, IsTerminal},
    os::unix::{ffi::OsStrExt, net::UnixStream, process::CommandExt},
    path::Path,
    process::{Command, ExitCode, Stdio},
};

// Only opt into a shell login. Never reinterpret a remote command, a subsystem,
// an option we don't know, or one of keyveil-ssh's private callback arguments.
fn shell_login(args: &[OsString]) -> bool {
    let Some((host, options)) = args.split_last() else {
        return false;
    };
    if host.is_empty() || host.as_bytes().starts_with(b"-") {
        return false;
    }
    let mut options = options.iter();
    while let Some(arg) = options.next() {
        if arg == "--" {
            return options.len() == 0;
        }
        let Some(flags) = arg.as_bytes().strip_prefix(b"-").filter(|f| !f.is_empty()) else {
            return false;
        };
        // A cluster can end in an option with an attached or separate value
        // (e.g. -vvp22 or -vvp 22).
        let Some(index) = flags
            .iter()
            .position(|flag| !b"46AaCKkqtvXxYy".contains(flag))
        else {
            continue;
        };
        let flag = flags[index];
        if !b"BbcDFIiJLlmoPpRS".contains(&flag) {
            return false;
        }
        let value = match &flags[index + 1..] {
            [] => match options.next() {
                Some(value) => value.as_os_str(),
                None => return false,
            },
            rest => OsStr::from_bytes(rest),
        };
        match flag {
            // A probe must not consume a config passed through a pipe.
            b'F' if value != "none" && value != "/dev/null" && !Path::new(value).is_file() => {
                return false;
            }
            b'o' => {
                let key = value
                    .as_bytes()
                    .trim_ascii_start()
                    .split(|b| b.is_ascii_whitespace() || *b == b'=')
                    .next()
                    .unwrap_or_default();
                if key.eq_ignore_ascii_case(b"LocalCommand")
                    || key.eq_ignore_ascii_case(b"PermitLocalCommand")
                {
                    return false;
                }
            }
            _ => {}
        }
    }
    true
}

// Let OpenSSH resolve Host, Match, Include and -F. Never print the config or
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
        // keyveil-ssh forces AskPass. Only select it when the daemon is
        // reachable, and never retry an SSH connection after starting it.
        && env::var_os("XDG_RUNTIME_DIR").is_some_and(|dir| {
            let dir = Path::new(&dir);
            dir.is_absolute() && UnixStream::connect(dir.join("keyveil/daemon.sock")).is_ok()
        })
}

fn launch(
    ssh: &Path,
    wrapper: &Path,
    args: &[OsString],
    interactive: impl FnOnce() -> bool,
) -> Command {
    let mut cmd = if shell_login(args) && interactive() && eligible(ssh, args) {
        let mut cmd = Command::new(wrapper);
        cmd.env("KEYVEIL_SSH_PROGRAM", ssh);
        cmd
    } else {
        Command::new(ssh)
    };
    cmd.args(args);
    cmd
}

fn main() -> ExitCode {
    let ssh = Path::new(option_env!("KEYVEIL_SSH_PROGRAM").unwrap_or_default());
    let wrapper = Path::new(option_env!("KEYVEIL_SSH_WRAPPER").unwrap_or_default());
    if !ssh.is_absolute() || !wrapper.is_absolute() {
        eprintln!("ssh: missing packaged OpenSSH or Keyveil path");
        return ExitCode::FAILURE;
    }
    let args: Vec<_> = env::args_os().skip(1).collect();
    let error = launch(ssh, wrapper, &args, interactive).exec();
    eprintln!("ssh: {error}");
    ExitCode::FAILURE
}

#[cfg(test)]
mod tests;
