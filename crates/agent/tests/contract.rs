use keyveil_agent::*;
use std::path::PathBuf;
#[test]
fn parses_literal_arguments_and_requires_impact() {
    let p = Invocation::parse(
        &["--impact", "説明", "--", "/bin/echo", "", "a\nb", "'"].map(String::from),
        PathBuf::from("/tmp"),
    )
    .unwrap();
    assert_eq!(p.arguments, ["", "a\nb", "'"]);
    assert!(
        Invocation::parse(
            &["--", "/bin/echo"].map(String::from),
            PathBuf::from("/tmp")
        )
        .is_err()
    );
}
#[test]
fn presentation_and_countdown_gate_launch_and_cancel_wins() {
    let mut g = LaunchGate::new(true);
    assert!(!g.ready(9000));
    assert!(g.presented(None, 0).is_err());
    g.presented(Some(10), 100).unwrap();
    assert!(!g.ready(3099));
    assert!(g.ready(3100));
    g.cancel();
    assert!(!g.ready(9999));
}
#[test]
fn claims_do_not_replace_detected_identity() {
    let identity = identify(
        &["/bin/codex".into()],
        Some("claimed"),
        Some("provider"),
        Some("model"),
    );
    assert_eq!(identity.harness.value.as_deref(), Some("codex"));
    assert_eq!(identity.harness.claim.as_deref(), Some("claimed"));
    assert_eq!(identity.provider.source, Source::Declared);
}
#[test]
fn literal_display_preserves_boundaries_and_control_characters() {
    let p = Invocation::parse(
        &["--impact", "説明", "--", "/bin/echo", "", "a\nb"].map(String::from),
        PathBuf::from("/tmp"),
    )
    .unwrap();
    assert_eq!(p.display_arguments(), "\"/bin/echo\" \"\" \"a\\nb\"");
    assert_eq!(&p.sudo_arguments(false)[..3], ["-k", "-A", "--"]);
    assert_eq!(&p.sudo_arguments(true)[..2], ["-A", "--"]);
}
#[test]
fn no_cache_still_requires_valid_presentation_and_launch_is_once() {
    let mut g = LaunchGate::new(false);
    assert!(g.mark_started(0).is_err());
    g.presented(Some(1), 0).unwrap();
    assert!(g.mark_started(0).is_ok());
    assert!(g.mark_started(0).is_err());
}
#[test]
fn opencode_does_not_imply_provider() {
    let id = identify(&["/bin/opencode".into()], None, None, None);
    assert_eq!(id.provider.source, Source::Unknown);
    assert_eq!(id.model_label(20), "モデル不明");
    assert_eq!(
        identify(&[], None, None, Some("abcdef")).model_label(4),
        "abc…"
    );
}
#[test]
fn rejects_nul_in_executable_and_cwd_before_presentation() {
    assert!(
        Invocation::parse(
            &["--impact", "x", "--", "/bin/a\0b"].map(String::from),
            PathBuf::from("/tmp")
        )
        .is_err()
    );
    assert!(
        Invocation::parse(
            &["--impact", "x", "--", "/bin/a"].map(String::from),
            PathBuf::from("/tmp/\0")
        )
        .is_err()
    );
}
#[test]
fn known_environment_hints_are_inferred_without_provider_guessing() {
    let id = identify_with_hints(
        &[],
        None,
        None,
        None,
        &[
            ("CODEX_THREAD_ID", "secret-session"),
            ("OPENAI_API_KEY", "secret"),
        ],
    );
    assert_eq!(id.harness.value.as_deref(), Some("codex"));
    assert_eq!(id.harness.source, Source::Inferred);
    assert_eq!(id.provider.source, Source::Unknown);
    assert!(!format!("{id:?}").contains("secret"));
}
#[test]
fn only_known_public_session_options_are_detected() {
    let id = identify_sessions(
        &[(
            "/bin/codex".into(),
            vec![
                "--oss".into(),
                "--local-provider".into(),
                "ollama".into(),
                "--model".into(),
                "gpt-5.5".into(),
            ],
        )],
        None,
        Some("claimed"),
        None,
    );
    assert_eq!(id.provider.value.as_deref(), Some("ollama"));
    assert_eq!(id.provider.source, Source::Detected);
    assert_eq!(id.provider.claim.as_deref(), Some("claimed"));
    assert_eq!(id.model.value.as_deref(), Some("gpt-5.5"));
    let unknown = identify_sessions(
        &[("/bin/codex".into(), vec!["--model".into(), "secret".into()])],
        None,
        None,
        None,
    );
    assert_eq!(unknown.model.source, Source::Unknown);
    assert!(!format!("{unknown:?}").contains("secret"));
}
#[test]
fn session_flags_after_separator_and_outer_harness_are_ignored() {
    let ignored = identify_sessions(
        &[(
            "/bin/codex".into(),
            vec!["--".into(), "--model".into(), "gpt-5.5".into()],
        )],
        None,
        None,
        None,
    );
    assert_eq!(ignored.model.source, Source::Unknown);
    let nested = identify_sessions(
        &[
            ("/bin/claude".into(), vec![]),
            (
                "/bin/codex".into(),
                vec!["--model".into(), "gpt-5.5".into()],
            ),
        ],
        None,
        None,
        None,
    );
    assert_eq!(nested.harness.value.as_deref(), Some("claude"));
    assert_eq!(nested.model.source, Source::Unknown);
}
#[test]
fn current_identity_retains_explicit_claim_provenance() {
    let mut inv = Invocation::parse(
        &["--impact", "x", "--", "/bin/echo"].map(String::from),
        "/tmp".into(),
    )
    .unwrap();
    inv.model = Some("declared-model".into());
    assert_eq!(
        identify_current(&inv).model.claim.as_deref(),
        Some("declared-model")
    );
}
#[test]
fn authentication_observation_requires_launch_and_rejection_blocks_start() {
    let mut gate = LaunchGate::new(false);
    assert!(gate.observe_authentication(false).is_err());
    gate.presented(Some(1), 0).unwrap();
    assert!(gate.observe_authentication(false).is_err());
    gate.mark_started(0).unwrap();
    gate.observe_authentication(false).unwrap();
    assert!(gate.observe_execution_started().is_err());
    assert!(!gate.ready(1));
    assert!(gate.mark_started(1).is_err());
}
