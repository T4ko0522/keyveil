use super::*;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
};
fn invocation(target: &Path) -> Invocation {
    Invocation::parse(
        &[
            "--impact".into(),
            "change permission".into(),
            "--".into(),
            keyveil_core::host::Program::Chmod
                .path()
                .to_str()
                .unwrap()
                .into(),
            "0600".into(),
            target.to_str().unwrap().into(),
        ],
        std::env::current_dir().unwrap(),
    )
    .unwrap()
}
#[test]
fn observes_permissions_without_reading_or_changing_contents() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("private");
    fs::write(&target, "DUMMY_SECRET_MUST_NOT_APPEAR").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let result = collect(&invocation(&target), "request");
    assert_eq!(result[0].changes[0].observed.file().unwrap().mode, 0o640);
    assert!(!format!("{result:?}").contains("DUMMY_SECRET"));
    assert_eq!(
        fs::metadata(target).unwrap().permissions().mode() & 0o7777,
        0o640
    );
}
#[test]
fn plans_reject_content_source_spoofing_and_unsupported_modes() {
    for json in [
        r#"{"changes":[],"source":"Provider"}"#,
        r#"{"changes":[{"target":"test","operation":{"type":"package","before":[],"after":["1"]}}]}"#,
        r#"{"changes":[{"target":"a","operation":{"type":"permissions","mode":"0600","content":"SECRET"}}]}"#,
        r#"{"changes":[{"target":"a","operation":{"type":"permissions","mode":"u+x"}}]}"#,
    ] {
        assert!(AgentPlan::parse(json).is_err());
    }
}
#[test]
fn unsupported_commands_missing_targets_and_symlinks_are_not_guessed() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("missing");
    assert!(collect(&invocation(&target), "r").is_empty());
    let mut inv = invocation(&target);
    inv.arguments = vec![
        "-R".into(),
        "0700".into(),
        temp.path().to_str().unwrap().into(),
    ];
    assert!(collect(&inv, "r").is_empty());
    let link = temp.path().join("link");
    std::os::unix::fs::symlink(temp.path(), &link).unwrap();
    assert!(collect(&invocation(&link), "r").is_empty());
}
#[test]
fn provider_requires_matching_request_and_command() {
    let inv = invocation(Path::new("/missing"));
    let expected = Binding::new("a", &inv);
    struct Adapter(Binding);
    impl ProviderAdapter for Adapter {
        fn preview(&self, _: &Binding) -> Option<ProviderPlan> {
            ProviderPlan::packages(
                &self.0,
                "tool",
                vec!["tool".into()],
                vec![],
                ProviderMetrics::default(),
            )
        }
    }
    assert!(ProviderPlan::bind(&expected, &Adapter(Binding::new("b", &inv))).is_none());
    let mut different = inv.clone();
    different.arguments.push("other".into());
    assert!(ProviderPlan::bind(&expected, &Adapter(Binding::new("a", &different))).is_none());
    let mut other = inv.clone();
    other.cwd = "/another".into();
    assert!(ProviderPlan::bind(&expected, &Adapter(Binding::new("a", &other))).is_none());
    other = inv.clone();
    other.executable = "/other".into();
    assert!(ProviderPlan::bind(&expected, &Adapter(Binding::new("a", &other))).is_none());
    assert!(ProviderPlan::bind(&expected, &Adapter(expected.clone())).is_some());
}
#[test]
fn provider_keeps_the_original_arguments_separate_from_the_tool_name() {
    let binding = Binding::new("a", &invocation(Path::new("/missing")));
    let command = ["nh", "os", "switch", "./two words#desktop", "-a"]
        .map(str::to_owned)
        .to_vec();
    let metrics = ProviderMetrics {
        size: Some((1234, 5678)),
        elapsed: Some(std::time::Duration::from_secs(83)),
    };
    let plan =
        ProviderPlan::packages(&binding, "nh os switch", command.clone(), vec![], metrics).unwrap();
    assert_eq!(
        plan.preview.source,
        Source::Provider {
            tool: "nh os switch".into(),
            command,
            metrics,
        }
    );
    for invalid in [
        vec![],
        vec!["".into()],
        vec!["tool".into(), "one\ntwo".into()],
    ] {
        assert!(ProviderPlan::packages(&binding, "tool", invalid, vec![], metrics).is_none());
    }
}
#[test]
fn agent_plan_is_request_local_and_excluded_from_serialized_invocation() {
    let json = r#"{"changes":[{"target":"PRIVATE_TARGET","operation":{"type":"permissions","mode":"0777"}}]}"#;
    let args = ["--impact", "test", "--plan-json", json, "--", "/bin/true"].map(str::to_owned);
    let inv = Invocation::parse(&args, "/tmp".into()).unwrap();
    let previews = collect(&inv, "request");
    assert_eq!(previews[0].source, Source::Agent);
    assert_eq!(previews[0].request_id, "request");
    assert!(
        !serde_json::to_string(&inv)
            .unwrap()
            .contains("PRIVATE_TARGET")
    );
    let mut duplicated = args.to_vec();
    duplicated.splice(0..0, ["--plan-json".into(), json.into()]);
    assert!(Invocation::parse(&duplicated, "/tmp".into()).is_err());
}
#[test]
fn executable_named_chmod_is_never_run_or_assumed_to_be_coreutils() {
    let temp = tempfile::tempdir().unwrap();
    let executable = temp.path().join("chmod");
    fs::write(&executable, b"unrecognized executable fixture").unwrap();
    fs::set_permissions(&executable, fs::Permissions::from_mode(0o755)).unwrap();
    let mut inv = invocation(temp.path());
    inv.executable = executable;
    assert!(collect(&inv, "r").is_empty());
}

#[test]
fn conflicting_agent_claim_keeps_native_observation_and_real_command() {
    let temp = tempfile::tempdir().unwrap();
    let target = temp.path().join("target");
    fs::write(&target, "").unwrap();
    fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    let mut inv = invocation(&target);
    inv.plan = Some(AgentPlan::parse(r#"{"changes":[{"target":"claimed-target","operation":{"type":"permissions","mode":"0777"}}]}"#).unwrap());
    let previews = collect(&inv, "r");
    assert_eq!(previews.len(), 2);
    assert_eq!(previews[0].source, Source::Native);
    assert_eq!(previews[0].changes[0].observed.file().unwrap().mode, 0o640);
    assert_eq!(
        previews[0].changes[0].operation,
        Operation::Permissions {
            mode: "0600".into()
        }
    );
    assert_eq!(previews[1].source, Source::Agent);
    assert_eq!(previews[1].changes[0].observed, Observation::Unobserved);
    assert_eq!(previews[1].changes[0].target, "claimed-target");
    assert_eq!(inv.arguments[0], "0600");
}

#[test]
fn directories_have_no_native_mode_prediction_even_with_setgid() {
    let temp = tempfile::tempdir().unwrap();
    for mode in [0o750, 0o2750] {
        fs::set_permissions(temp.path(), fs::Permissions::from_mode(mode)).unwrap();
        let result = collect(&invocation(temp.path()), "request");
        assert!(result.is_empty());
        assert_eq!(
            fs::metadata(temp.path()).unwrap().permissions().mode() & 0o7777,
            mode
        );
    }
}

fn tool(name: &str, args: &[&str], dir: &Path) -> Invocation {
    let mut inv = invocation(dir);
    use keyveil_core::host::Program;
    inv.executable = match name {
        "chmod" => Program::Chmod,
        "chown" => Program::Chown,
        "chgrp" => Program::Chgrp,
        "rm" => Program::Rm,
        "systemctl" => Program::Systemctl,
        _ => panic!("unknown fixture tool"),
    }
    .path()
    .into();
    inv.cwd = dir.into();
    inv.arguments = args.iter().map(|s| s.to_string()).collect();
    inv
}

#[test]
fn native_ownership_only_accepts_explicit_ids() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("file"), "dummy").unwrap();
    for (cmd, value, uid, gid) in [
        ("chown", "+42", Some(42), None),
        ("chown", "+42:+43", Some(42), Some(43)),
        ("chown", ":+43", None, Some(43)),
        ("chgrp", "+43", None, Some(43)),
    ] {
        let inv = tool(cmd, &[value, "--", "file"], tmp.path());
        let plans = collect(&inv, "test");
        assert_eq!(plans.len(), 1);
        let observed = plans[0].changes[0].observed.file().unwrap();
        let meta = fs::metadata(tmp.path().join("file")).unwrap();
        assert_eq!((observed.uid, observed.gid), (meta.uid(), meta.gid()));
        assert_eq!(
            plans[0].changes[0].operation,
            Operation::Ownership { uid, gid }
        );
    }
    for value in [
        "123",
        ":+",
        "root",
        "+1:",
        "+2:123",
        "+4294967295",
        "+3:+4:+5",
        "++1",
    ] {
        assert!(collect(&tool("chown", &[value, "file"], tmp.path()), "t").is_empty());
    }
}

#[test]
fn native_removal_never_follows_links_or_reports_partial_sets() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("file"), "PRIVATE_DATA").unwrap();
    fs::hard_link(p.join("file"), p.join("-file")).unwrap();
    std::os::unix::fs::symlink(p.join("file"), p.join("alias")).unwrap();
    let plans = collect(&tool("rm", &["--", "file", "-file"], p), "id");
    assert_eq!(plans.len(), 1);
    assert_eq!(plans[0].changes.len(), 2);
    for change in &plans[0].changes {
        assert_eq!(change.operation, Operation::Remove);
        let state = change.observed.file().unwrap();
        assert_eq!((state.links, state.size), (2, 12));
    }
    assert!(!format!("{plans:?}").contains("PRIVATE_DATA"));
    for args in [
        &["file", "missing"][..],
        &["alias"],
        &["-file"],
        &["-r", "."],
        &["-i", "file"],
        &["file/"],
        &["file", "file"],
        &["file", "--force"],
    ] {
        assert!(collect(&tool("rm", args, p), "id").is_empty());
    }
    assert!(p.join("file").is_file() && p.join("-file").is_file());
}

#[test]
fn multicall_binary_must_not_confuse_rm_with_chmod() {
    let tmp = tempfile::tempdir().unwrap();
    fs::write(tmp.path().join("file"), "dummy").unwrap();
    let inv = tool("rm", &["600", "file"], tmp.path());
    assert!(collect(&inv, "id").is_empty());
}

#[test]
fn native_service_requires_a_single_observed_system_unit() {
    let args = ["restart", "demo.service"].map(String::from);
    let change = native::unit_change(&args, |unit| {
        assert_eq!(unit, "demo.service");
        Some("active".into())
    })
    .unwrap();
    assert_eq!(
        change.operation,
        Operation::Service {
            action: ServiceAction::Restart
        }
    );
    assert_eq!(change.observed, Observation::Service("active".into()));
    assert!(native::unit_change(&args, |_| None).is_none());
    for args in [
        &["--user", "restart", "demo.service"][..],
        &["stop", "a.service", "b.service"],
        &["enable", "a.service"],
        &["is-active", "a.service"],
    ] {
        let args = args.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert!(native::unit_change(&args, |_| panic!("must skip lookup")).is_none());
    }
}

#[test]
#[ignore = "requires a local system bus and dbus.service"]
fn native_service_only_reads_state_of_loaded_unit() {
    let inv = tool("systemctl", &["restart", "dbus.service"], Path::new("/"));
    let result = collect(&inv, "id");
    assert_eq!(result.len(), 1);
    assert_eq!(
        result[0].changes[0].observed,
        Observation::Service("active".into())
    );
}
