//! Entrypoint for separately packaged, statically linked elevation plugins.
use crate::{run_sudo, session};
use keyveil_agent::{Invocation, preview::ProviderAdapter};
use keyveil_core::{Config, japanese};
use std::{
    env, io,
    os::unix::process::CommandExt,
    path::Path,
    process::{Command, ExitCode},
};

/// Convert only the tool's supported local request into literal arguments.
/// The UI and the terminal service both read the normalized invocation.
pub trait Plugin: ProviderAdapter {
    fn command(&self, args: &[String]) -> Option<Vec<String>>;
    fn impact(&self, japanese: bool) -> &'static str;
}

pub fn run(plugin: impl Plugin) -> ExitCode {
    match start(&plugin) {
        Ok(code) => ExitCode::from(code),
        Err(_) => {
            eprintln!(
                "{}",
                if japanese() {
                    "Keyveil が適用要求または変更予定を確認できませんでした。"
                } else {
                    "Keyveil could not verify the activation request or its preview."
                }
            );
            ExitCode::FAILURE
        }
    }
}

fn start(plugin: &impl Plugin) -> io::Result<u8> {
    let args = env::args_os()
        .skip(1)
        .map(|s| s.into_string().map_err(|_| io::ErrorKind::InvalidInput))
        .collect::<Result<Vec<_>, _>>()?;
    if let [cmd, dir, key] = args.as_slice()
        && cmd == "sudo-session"
    {
        session::serve(Path::new(dir), key)?;
        return Ok(0);
    }
    let impact = plugin.impact(japanese());
    if let [cmd, option, text, sep, ..] = args.as_slice()
        && cmd == "sudo"
        && option == "--impact"
        && text == impact
        && sep == "--"
    {
        let inv = Invocation::parse(&args[1..], env::current_dir()?)
            .map_err(|_| io::ErrorKind::InvalidInput)?;
        return run_sudo(Config::load()?, inv, Some(plugin));
    }
    let command = plugin.command(&args).ok_or(io::ErrorKind::InvalidInput)?;
    // The service verifies /proc/<peer>/exe and recovers argv from the peer.
    // Never send a second command or an environment over its control socket.
    Err(Command::new(env::current_exe()?)
        .args(["sudo", "--impact", impact, "--"])
        .args(command)
        .exec())
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyveil_agent::preview::{Binding, PackageChange, ProviderPlan};
    use std::fs;

    struct Fixture;
    impl ProviderAdapter for Fixture {
        fn preview(&self, binding: &Binding) -> Option<ProviderPlan> {
            ProviderPlan::packages(
                binding,
                "fixture",
                vec!["fixture".into(), "private-origin".into()],
                vec![PackageChange {
                    name: "private-package".into(),
                    before: vec![],
                    after: vec!["1".into()],
                    size: None,
                }],
                Default::default(),
            )
        }
    }

    #[test]
    fn plugin_requires_a_lease_and_keeps_the_plan_out_of_history() {
        if env::var_os("KEYVEIL_TEST_ISOLATED_PLUGIN").is_some() {
            let mut config = Config::default();
            config.agent_sudo.use_auth_cache = true;
            let inv = Invocation::parse(
                &[
                    "--impact",
                    "private-impact",
                    "--",
                    "/test/worker",
                    "private-arg",
                ]
                .map(str::to_owned),
                env::current_dir().unwrap(),
            )
            .unwrap();
            assert_eq!(run_sudo(config, inv, Some(&Fixture)).unwrap(), 1);
            return;
        }
        let temp = tempfile::tempdir().unwrap();
        let status = Command::new(env::current_exe().unwrap())
            .env_clear()
            .env("HOME", temp.path())
            .env("XDG_RUNTIME_DIR", temp.path())
            .env("KEYVEIL_TEST_ISOLATED_PLUGIN", "1")
            .current_dir(temp.path())
            .args([
                "--exact",
                "plugin::tests::plugin_requires_a_lease_and_keeps_the_plan_out_of_history",
            ])
            .status()
            .unwrap();
        assert!(status.success());
        let history =
            fs::read_to_string(temp.path().join(".local/state/keyveil/audit.jsonl")).unwrap();
        assert_eq!(history.lines().count(), 2);
        assert!(!history.contains("private-"));
        assert!(history.contains("\"reason\":\"unavailable\""));
        for row in history.lines() {
            let row: keyveil_history::Record = serde_json::from_str(row).unwrap();
            assert_eq!(row.kind, "plugin-sudo");
            assert!(!row.use_auth_cache);
        }
    }
}
