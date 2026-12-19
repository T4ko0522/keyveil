use super::*;
fn invocation(target: &Path) -> Invocation {
    Invocation::parse(
        &[
            "--impact".into(),
            "change permission".into(),
            "--".into(),
            [
                "/usr/bin/chmod",
                "/bin/chmod",
                "/run/current-system/sw/bin/chmod",
            ]
            .into_iter()
            .find(|path| Path::new(path).is_file())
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
    assert_eq!(result[0].observed_modes, vec![Some(0o640)]);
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
    let plan = || {
        AgentPlan::parse(r#"{"changes":[{"target":"/missing","operation":{"type":"remove"}}]}"#)
            .unwrap()
    };
    struct Adapter(Binding, AgentPlan);
    impl ProviderAdapter for Adapter {
        fn tool(&self) -> &str {
            "tool"
        }
        fn generated_for(&self) -> &Binding {
            &self.0
        }
        fn plan(&self) -> &AgentPlan {
            &self.1
        }
    }
    assert!(ProviderPlan::bind(&expected, &Adapter(Binding::new("b", &inv), plan())).is_none());
    let mut different = inv.clone();
    different.arguments.push("other".into());
    assert!(
        ProviderPlan::bind(&expected, &Adapter(Binding::new("a", &different), plan())).is_none()
    );
    assert!(ProviderPlan::bind(&expected, &Adapter(expected.clone(), plan())).is_some());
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
    assert_eq!(previews[0].observed_modes[0], Some(0o640));
    assert_eq!(
        previews[0].changes[0].operation,
        Operation::Permissions {
            mode: "0600".into()
        }
    );
    assert_eq!(previews[1].source, Source::Agent);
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
