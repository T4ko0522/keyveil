mod closures;
mod diff;
mod request;

use keyveil_agent::preview::{Binding, ProviderAdapter, ProviderPlan};
use keyveil_cli::plugin::Plugin;
use rustix::process::{geteuid, getppid};
use std::{
    env,
    ffi::OsString,
    fs, io,
    os::unix::{fs::PermissionsExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
};

fn nh() -> io::Result<PathBuf> {
    fs::canonicalize(option_env!("KEYVEIL_NH_PROGRAM").unwrap_or("/run/current-system/sw/bin/nh"))
}

fn switch(args: &[OsString]) -> bool {
    matches!(args, [os, action, ..] if os == "os" && action == "switch")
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
    let mut ask = false;
    let mut flake = false;
    for arg in &args[2..] {
        match arg.to_str() {
            Some("--help" | "-h") => return Ok(command),
            Some("--ask" | "-a") if !ask => ask = true,
            Some(s) if !s.is_empty() && !s.starts_with('-') && !flake => flake = true,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "Keyveil supports local nh os switch [--ask] [FLAKE]",
                ));
            }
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

fn caller() -> Option<PathBuf> {
    if geteuid().is_root() {
        return None;
    }
    let program = nh().ok()?;
    let parent = PathBuf::from(format!("/proc/{}", getppid()?.as_raw_nonzero()));
    if fs::read_link(parent.join("exe")).ok()? != program {
        return None;
    }
    let cmdline = fs::read(parent.join("cmdline")).ok()?;
    let mut args = cmdline.split(|b| *b == 0).skip(1);
    (args.next()? == b"os" && args.next()? == b"switch").then_some(program)
}

pub struct Nh;

impl Plugin for Nh {
    fn command(&self, args: &[String]) -> Option<Vec<String>> {
        let program = caller()?;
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
        let program = caller()?;
        let mut args = vec![binding.executable().to_str()?.to_owned()];
        args.extend_from_slice(binding.arguments());
        let activation = request::worker(&args, &program)?;
        let changes = closures::changes(activation.system)?;
        ProviderPlan::packages(binding, "nh os switch", changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
