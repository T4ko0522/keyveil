mod closures;
mod diff;
mod request;

use keyveil_agent::preview::{Binding, ProviderAdapter, ProviderMetrics, ProviderPlan};
use keyveil_cli::plugin::Plugin;
use rustix::process::{geteuid, getppid};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs, io,
    os::unix::{ffi::OsStrExt, fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

fn nh() -> io::Result<PathBuf> {
    fs::canonicalize(option_env!("KEYVEIL_NH_PROGRAM").unwrap_or("/run/current-system/sw/bin/nh"))
}

fn switch(args: &[impl AsRef<OsStr>]) -> bool {
    matches!(args, [os, action, ..] if os.as_ref() == "os" && action.as_ref() == "switch")
}

enum SwitchMode {
    Activate,
    Help,
}

fn parse_switch(args: &[impl AsRef<OsStr>]) -> Option<SwitchMode> {
    if !switch(args) {
        return None;
    }
    let mut ask = false;
    let mut flake = false;
    for arg in &args[2..] {
        match arg.as_ref().to_str() {
            Some("--help" | "-h") => return Some(SwitchMode::Help),
            Some("--ask" | "-a") if !ask => ask = true,
            Some(s) if !s.is_empty() && !s.starts_with('-') && !flake => flake = true,
            _ => return None,
        }
    }
    Some(SwitchMode::Activate)
}

fn launch(program: &Path, helper: &Path, args: &[OsString]) -> io::Result<Command> {
    let mut command = Command::new(program);
    command.args(args);
    if !switch(args) {
        // nh accepts global flags on either side of "os". Never pass an
        // alternate spelling of a switch through with the default strategy.
        if let Some(index) = args.iter().position(|arg| arg == "os")
            && args[index + 1..].iter().any(|arg| arg == "switch")
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Keyveil requires nh os switch [--ask] [FLAKE]",
            ));
        }
        return Ok(command);
    }
    match parse_switch(args) {
        Some(SwitchMode::Activate) => (),
        Some(SwitchMode::Help) => return Ok(command),
        None => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Keyveil supports local nh os switch [--ask] [FLAKE]",
            ));
        }
    }
    let mut strategy = OsString::from("program:");
    strategy.push(helper);
    command.env("NH_ELEVATION_STRATEGY", strategy);
    // Keep build-side Nix settings (which can contain credentials) out of the helper argv.
    command.env("NH_PRESERVE_ENV", "0");
    Ok(command)
}

/// Only the child nh gets a custom elevation strategy.
pub fn run() -> io::Error {
    fn prepare() -> io::Result<Command> {
        let args: Vec<_> = env::args_os().skip(1).collect();
        let program = nh()?;
        let this = env::current_exe()?;
        if program == this {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let helper = this.with_file_name("keyveil-nh");
        if switch(&args) {
            let meta = helper.metadata()?;
            if geteuid().is_root() || !meta.is_file() || meta.permissions().mode() & 0o111 == 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
        }
        launch(&program, &helper, &args)
    }
    match prepare() {
        Ok(mut command) => command.exec(),
        Err(error) => error,
    }
}

struct Caller {
    program: PathBuf,
    command: Vec<String>,
    started: Option<Duration>,
}

fn process_started(stat: &[u8], ticks_per_second: u64) -> Option<Duration> {
    let end = stat.iter().rposition(|byte| *byte == b')')?;
    let start = stat[end + 1..]
        .split(u8::is_ascii_whitespace)
        .filter(|field| !field.is_empty())
        .nth(19)?;
    let ticks = std::str::from_utf8(start).ok()?.parse::<u64>().ok()?;
    if ticks_per_second == 0 {
        return None;
    }
    let nanos = u128::from(ticks % ticks_per_second) * 1_000_000_000 / u128::from(ticks_per_second);
    Some(Duration::new(ticks / ticks_per_second, nanos as u32))
}

fn elapsed_since(started: Option<Duration>) -> Option<Duration> {
    use rustix::time::{DynamicClockId, clock_gettime_dynamic};
    let started = started?;
    let now = Duration::try_from(clock_gettime_dynamic(DynamicClockId::Boottime).ok()?).ok()?;
    now.checked_sub(started)
}

fn caller_command(cmdline: &[u8]) -> Option<Vec<String>> {
    let args = cmdline
        .strip_suffix(&[0])?
        .split(|byte| *byte == 0)
        .skip(1)
        .map(OsStr::from_bytes)
        .collect::<Vec<_>>();
    if !matches!(parse_switch(&args), Some(SwitchMode::Activate)) {
        return None;
    }
    let mut command = vec!["nh".into()];
    command.extend(
        args.into_iter()
            .map(|arg| arg.to_str().map(str::to_owned))
            .collect::<Option<Vec<_>>>()?,
    );
    Some(command)
}

fn caller() -> Option<Caller> {
    if geteuid().is_root() {
        return None;
    }
    let program = nh().ok()?;
    let parent = PathBuf::from(format!("/proc/{}", getppid()?.as_raw_nonzero()));
    if fs::read_link(parent.join("exe")).ok()? != program {
        return None;
    }
    let cmdline = fs::read(parent.join("cmdline")).ok()?;
    Some(Caller {
        program,
        command: caller_command(&cmdline)?,
        started: fs::read(parent.join("stat"))
            .ok()
            .and_then(|stat| process_started(&stat, rustix::param::clock_ticks_per_second())),
    })
}

pub struct Nh;

impl Plugin for Nh {
    fn command(&self, args: &[String]) -> Option<Vec<String>> {
        let Caller { program, .. } = caller()?;
        let activation = request::parse(args, &program)?;
        Some(vec![
            program.to_str()?.into(),
            "__privileged".into(),
            activation.json.into(),
        ])
    }

    fn impact(&self, japanese: bool) -> &'static str {
        if japanese {
            "NixOS の構成を現在のシステムと次回起動に適用します"
        } else {
            "Activate the NixOS configuration now and on next boot"
        }
    }
}

impl ProviderAdapter for Nh {
    fn preview(&self, binding: &Binding) -> Option<ProviderPlan> {
        let Caller {
            program,
            command,
            started,
        } = caller()?;
        let mut args = vec![binding.executable().to_str()?.to_owned()];
        args.extend_from_slice(binding.arguments());
        let activation = request::worker(&args, &program)?;
        let comparison = closures::changes(activation.system)?;
        ProviderPlan::packages(
            binding,
            "nh os switch",
            command,
            comparison.changes,
            ProviderMetrics {
                size: comparison.size,
                elapsed: elapsed_since(started),
            },
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_start_handles_spaces_and_parentheses_in_comm() {
        let stat = b"17 (a ) b) S 42 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 12345 20";
        assert_eq!(
            process_started(stat, 100),
            Some(std::time::Duration::from_millis(123450))
        );
        assert_eq!(
            process_started(stat, 3),
            Some(std::time::Duration::from_secs(4115))
        );
    }

    #[test]
    fn process_start_rejects_incomplete_and_invalid_times() {
        for stat in [
            b"".as_slice(),
            b"17 no comm S 42",
            b"17 (comm) S 42",
            b"17 (comm) S 42 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 -1 20",
            b"17 (comm) S 42 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18446744073709551616 20",
        ] {
            assert!(process_started(stat, 100).is_none());
        }
        let stat = b"17 (comm) S 42 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 1 20";
        assert!(process_started(stat, 0).is_none());
        assert_eq!(
            process_started(stat, 3),
            Some(std::time::Duration::from_nanos(333333333))
        );
    }

    #[test]
    fn elapsed_time_is_optional_and_rejects_a_future_start() {
        assert_eq!(elapsed_since(None), None);
        assert_eq!(elapsed_since(Some(std::time::Duration::MAX)), None);
    }

    #[test]
    fn caller_command_preserves_supported_arguments_and_ignores_argv_zero() {
        for (cmdline, expected) in [
            (
                b"untrusted name\0os\0switch\0".as_slice(),
                vec!["nh", "os", "switch"],
            ),
            (
                b"--target-host=elsewhere\0os\0switch\0--ask\0/tmp/two words#desktop\0",
                vec!["nh", "os", "switch", "--ask", "/tmp/two words#desktop"],
            ),
            (
                b"\xff\0os\0switch\0/tmp/two words#desktop\0-a\0",
                vec!["nh", "os", "switch", "/tmp/two words#desktop", "-a"],
            ),
            (
                b"nh\0os\0switch\0.#desktop\0--ask\0",
                vec!["nh", "os", "switch", ".#desktop", "--ask"],
            ),
            (
                b"nh\0os\0switch\0-a\0.#desktop\0",
                vec!["nh", "os", "switch", "-a", ".#desktop"],
            ),
            (
                b"nh\0os\0switch\0--ask\0",
                vec!["nh", "os", "switch", "--ask"],
            ),
        ] {
            let command = caller_command(cmdline).unwrap();
            assert_eq!(command, expected);
            let args = command[1..].iter().map(OsString::from).collect::<Vec<_>>();
            let launched = launch(
                Path::new("/opt/bin/nh"),
                Path::new("/opt/bin/keyveil-nh"),
                &args,
            )
            .unwrap();
            assert!(launched.get_args().eq(&args));
            assert_eq!(launched.get_envs().count(), 2);
        }
    }

    #[test]
    fn caller_command_rejects_unsupported_or_disguised_requests() {
        for cmdline in [
            b"nh os switch\0".as_slice(),
            b"nh\0os\0build\0",
            b"nh\0-v\0os\0switch\0",
            b"nh\0os\0--verbose\0switch\0",
            b"nh\0os\0switch\0--help\0",
            b"nh\0os\0switch\0--target-host=elsewhere\0",
            b"nh\0os\0switch\0--elevation-strategy\0auto\0",
            b"nh\0os\0switch\0--ask\0-a\0",
            b"nh\0os\0switch\0one\0two\0",
            b"nh\0os\0switch\0\0",
            b"nh\0os\0switch\0/tmp/invalid\xff\0",
            b"nh\0os\0switch",
        ] {
            assert!(caller_command(cmdline).is_none(), "{cmdline:?}");
        }
    }

    #[test]
    fn only_switch_gets_a_private_elevation_program() {
        let helper = Path::new("/opt/bin/keyveil-nh");
        let program = Path::new("/opt/bin/nh");
        for args in [
            vec!["-v", "os", "switch"],
            vec!["os", "--verbose", "switch"],
            vec!["--elevation-strategy", "auto", "os", "switch"],
        ] {
            assert!(
                launch(
                    program,
                    helper,
                    &args.into_iter().map(OsString::from).collect::<Vec<_>>()
                )
                .is_err()
            );
        }
        let build = launch(program, helper, &["os", "build"].map(OsString::from)).unwrap();
        assert_eq!(build.get_program(), program);
        assert_eq!(build.get_envs().count(), 0);
        let switch = launch(
            program,
            helper,
            &["os", "switch", ".#desktop"].map(OsString::from),
        )
        .unwrap();
        assert!(
            switch
                .get_envs()
                .any(|(key, value)| key == "NH_ELEVATION_STRATEGY"
                    && value == Some("program:/opt/bin/keyveil-nh".as_ref()))
        );
        assert!(
            switch
                .get_envs()
                .any(|(key, value)| key == "NH_PRESERVE_ENV" && value == Some("0".as_ref()))
        );
        assert!(switch.get_args().eq(["os", "switch", ".#desktop"]));
        for extra in [
            "--target-host=elsewhere",
            "--elevation-strategy",
            "-eauto",
            "--no-validate",
            "--update",
        ] {
            assert!(
                launch(
                    program,
                    helper,
                    &["os", "switch", extra].map(OsString::from)
                )
                .is_err()
            );
        }
    }
}
