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
fn only_known_public_session_options_are_inferred() {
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
    assert_eq!(id.provider.source, Source::Inferred);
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
        identify_current(&inv, &Default::default())
            .model
            .claim
            .as_deref(),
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
    use std::os::unix::process::ExitStatusExt;
    gate.observe_exit(std::process::ExitStatus::from_raw(256))
        .unwrap();
    assert_eq!(
        gate.execution(),
        keyveil_agent::ExecutionState::Finished(keyveil_agent::Outcome::Failed)
    );
}

#[test]
fn session_markers_are_inferred_only_when_unambiguous() {
    for (key, expected) in [
        ("CLAUDE_CODE_SESSION_ID", "claude"),
        ("OPENCODE_SESSION_ID", "opencode"),
        ("CODEX_SESSION_ID", "codex"),
        ("GEMINI_CLI", "gemini"),
    ] {
        let id = identify_with_hints(&[], None, None, None, &[(key, "private")]);
        assert_eq!(id.harness.value.as_deref(), Some(expected));
        assert_eq!(id.harness.source, Source::Inferred);
        assert_eq!(id.provider.source, Source::Unknown);
    }
    let hints = [("CLAUDECODE", "1"), ("OPENCODE_SESSION_ID", "private")];
    let id = identify_with_hints(&[], Some("user"), None, None, &hints);
    assert_eq!(id.harness.source, Source::Declared);
    assert_eq!(
        identify_with_hints(&["/bin/gemini".into()], None, None, None, &hints)
            .harness
            .value
            .as_deref(),
        Some("gemini")
    );
}

fn session(exe: &str, args: &[&str]) -> (PathBuf, Vec<String>) {
    (exe.into(), args.iter().map(|s| s.to_string()).collect())
}

#[test]
fn model_flags_are_harness_specific_and_never_prove_the_endpoint() {
    for (exe, args, model, provider) in [
        (
            "claude",
            vec!["--model", "sonnet"],
            "sonnet",
            Some("anthropic"),
        ),
        (
            "gemini",
            vec!["-m", "gemini-2.5-pro"],
            "gemini-2.5-pro",
            Some("google"),
        ),
        (
            "opencode",
            vec!["run", "--model=openrouter/anthropic/claude-sonnet-4"],
            "anthropic/claude-sonnet-4",
            Some("openrouter"),
        ),
        (
            "opencode",
            vec!["-m", "openai/gpt-5.5"],
            "gpt-5.5",
            Some("openai"),
        ),
        (
            "codex",
            vec!["exec", "--model=gpt-5.5"],
            "gpt-5.5",
            Some("openai"),
        ),
    ] {
        let id = identify_sessions(&[session(exe, &args)], None, None, Some("declared"));
        assert_eq!(id.model.value.as_deref(), Some(model));
        assert_eq!(id.model.source, Source::Inferred);
        assert_eq!(id.model.claim.as_deref(), Some("declared"));
        assert_eq!(id.provider.value.as_deref(), provider);
        if provider.is_some() {
            assert_eq!(id.provider.source, Source::Inferred);
        }
    }
}

#[test]
fn nearest_node_entrypoint_or_nix_binary_wins() {
    let outer = session("codex", &["--model", "gpt-5"]);
    for (exe, args, name) in [
        (
            "node",
            vec![
                "/lib/node_modules/@google/gemini-cli/dist/index.js",
                "--model",
                "gemini-2.5-pro",
            ],
            "gemini",
        ),
        (
            "node",
            vec!["/lib/node_modules/@anthropic-ai/claude-code/cli.js"],
            "claude",
        ),
        (
            "node",
            vec!["/lib/node_modules/opencode-ai/bin/opencode"],
            "opencode",
        ),
        (
            "/nix/store/hash-claude-code/bin/.claude-wrapped",
            vec![],
            "claude",
        ),
    ] {
        let id = identify_sessions(&[session(exe, &args), outer.clone()], None, None, None);
        assert_eq!(id.harness.value.as_deref(), Some(name));
        assert_eq!(id.harness.source, Source::Detected);
        assert_eq!(
            id.model.value.as_deref(),
            (name == "gemini").then_some("gemini-2.5-pro")
        );
    }
    let decoy = session(
        "node",
        &[
            "/tmp/tool.js",
            "/lib/node_modules/@google/gemini-cli/dist/index.js",
        ],
    );
    let id = identify_sessions(&[decoy, outer], None, None, None);
    assert_eq!(id.harness.value.as_deref(), Some("codex"));
}

#[test]
fn codex_exec_keeps_global_options_and_rejects_conflicting_models() {
    let id = identify_sessions(
        &[session(
            "codex",
            &["--oss", "exec", "--local-provider=lmstudio", "-m", "gpt-5"],
        )],
        None,
        None,
        None,
    );
    assert_eq!(id.provider.value.as_deref(), Some("lmstudio"));
    assert_eq!(id.model.value.as_deref(), Some("gpt-5"));
    let conflict = identify_sessions(
        &[session(
            "codex",
            &["--model=gpt-5", "exec", "-m", "gpt-5.5"],
        )],
        None,
        None,
        Some("user"),
    );
    assert_eq!(conflict.model.source, Source::Declared);
}

#[test]
fn private_arguments_and_ambiguous_options_do_not_reach_identity() {
    for (exe, args) in [
        ("gemini", vec!["prompt", "--model", "gemini-2.5-pro"]),
        ("claude", vec!["--unknown", "--model", "sonnet"]),
        ("claude", vec!["--model", "sonnet", "--model=opus"]),
        ("opencode", vec!["run", "-m", "private/gpt-5"]),
        (
            "opencode",
            vec!["run", "--model", "openrouter/anthropic/private"],
        ),
        ("codex", vec!["--model", "--", "-m", "gpt-5"]),
    ] {
        let id = identify_sessions(&[session(exe, &args)], None, None, None);
        assert_eq!(id.model.source, Source::Unknown);
        assert!(!format!("{id:?}").contains("private"));
    }
}

#[test]
fn unparsed_overrides_invalidate_launch_hints() {
    let id = identify_sessions(
        &[session(
            "codex",
            &[
                "--oss",
                "--local-provider",
                "ollama",
                "-c",
                "model_provider=other",
            ],
        )],
        None,
        Some("user"),
        None,
    );
    assert_eq!(id.provider.source, Source::Declared);
}

#[test]
fn cloud_switches_infer_the_service_and_preserve_claims() {
    for (marker, switch, enabled, expected) in [
        ("CLAUDECODE", "CLAUDE_CODE_USE_BEDROCK", "1", "bedrock"),
        (
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_USE_VERTEX",
            "true",
            "vertex",
        ),
        ("CLAUDECODE", "CLAUDE_CODE_USE_FOUNDRY", "1", "azure"),
        ("GEMINI_CLI", "GOOGLE_GENAI_USE_VERTEXAI", "true", "vertex"),
    ] {
        let id = identify_with_hints(
            &[],
            None,
            Some("claimed"),
            None,
            &[(marker, "present"), (switch, enabled)],
        );
        assert_eq!(id.provider.value.as_deref(), Some(expected));
        assert_eq!(id.provider.source, Source::Inferred);
        assert_eq!(id.provider.claim.as_deref(), Some("claimed"));
    }
}

#[test]
fn endpoint_overrides_use_only_exact_public_hosts() {
    for (exe, key, url, expected) in [
        (
            "claude",
            "ANTHROPIC_BASE_URL",
            "https://api.anthropic.com",
            Some("anthropic"),
        ),
        (
            "claude",
            "ANTHROPIC_BEDROCK_BASE_URL",
            "https://openrouter.ai/api/private",
            Some("openrouter"),
        ),
        (
            "gemini",
            "GOOGLE_GEMINI_BASE_URL",
            "https://generativelanguage.googleapis.com",
            Some("google"),
        ),
        (
            "gemini",
            "GOOGLE_VERTEX_BASE_URL",
            "https://OPENROUTER.AI:443/api",
            Some("openrouter"),
        ),
        (
            "gemini",
            "GOOGLE_GEMINI_BASE_URL",
            "https://openrouter.ai.private",
            None,
        ),
        (
            "claude",
            "ANTHROPIC_BASE_URL",
            "https://private@api.anthropic.com",
            None,
        ),
    ] {
        let mut env = vec![(key, url)];
        if key == "ANTHROPIC_BEDROCK_BASE_URL" {
            env.push(("CLAUDE_CODE_USE_BEDROCK", "1"));
        }
        if key == "GOOGLE_VERTEX_BASE_URL" {
            env.push(("GOOGLE_GENAI_USE_VERTEXAI", "true"));
        }
        let id = identify_with_hints(&[exe.into()], None, None, None, &env);
        assert_eq!(id.provider.value.as_deref(), expected);
        assert!(!format!("{id:?}").contains("private"));
    }
}

#[test]
fn ambiguous_or_unrelated_routes_do_not_replace_claims() {
    for (exe, env) in [
        (
            "claude",
            vec![
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
                ("CLAUDE_CODE_USE_VERTEX", "1"),
            ],
        ),
        (
            "claude",
            vec![
                ("CLAUDE_CODE_USE_VERTEX", "1"),
                ("ANTHROPIC_VERTEX_BASE_URL", "https://private.invalid"),
            ],
        ),
        (
            "gemini",
            vec![
                ("GOOGLE_GENAI_USE_VERTEXAI", "true"),
                ("GOOGLE_VERTEX_BASE_URL", "invalid"),
            ],
        ),
        (
            "gemini",
            vec![
                ("GOOGLE_GENAI_USE_VERTEXAI", "false"),
                ("GOOGLE_GEMINI_BASE_URL", "https://unknown.invalid"),
            ],
        ),
        (
            "claude",
            vec![
                ("CLAUDE_CODE_USE_FOUNDRY", "0"),
                ("ANTHROPIC_BASE_URL", "https://unknown.invalid"),
            ],
        ),
    ] {
        let id = identify_with_hints(&[exe.into()], None, Some("user"), None, &env);
        assert_eq!(id.provider.source, Source::Declared);
        assert_eq!(id.provider.value.as_deref(), Some("user"));
    }
    let id = identify_with_hints(
        &[],
        Some("claude"),
        None,
        None,
        &[("CLAUDE_CODE_USE_BEDROCK", "1")],
    );
    assert_eq!(id.provider.source, Source::Unknown);
}

#[test]
fn agy_and_cursor_take_precedence_over_outer_harnesses() {
    for (exe, name) in [("agy", "antigravity"), ("cursor-agent", "cursor")] {
        let id = identify_sessions(
            &[session(exe, &[]), session("codex", &["--model", "gpt-5"])],
            Some("other"),
            None,
            None,
        );
        assert_eq!(id.harness.value.as_deref(), Some(name));
        assert_eq!(id.harness.source, Source::Detected);
        assert_eq!(id.harness.claim.as_deref(), Some("other"));
        assert_eq!(id.provider.source, Source::Inferred);
        assert_eq!(id.model.source, Source::Unknown);
    }
    for exe in ["agent", "cursor", "antigravity"] {
        assert_eq!(
            identify(&[exe.into()], None, None, None).harness.source,
            Source::Unknown
        );
    }
}

#[test]
fn cursor_launcher_matches_only_its_versioned_node_entrypoint() {
    let entry = "/home/test/.local/share/cursor-agent/versions/2026.12.15-99da7c2/index.js";
    for args in [
        vec![entry],
        vec!["--use-system-ca", entry],
        vec!["--disable-sigusr1", "--use-system-ca", entry],
    ] {
        let id = identify_sessions(&[session("/bin/node", &args)], None, None, None);
        assert_eq!(id.harness.value.as_deref(), Some("cursor"));
    }
    for args in [
        vec!["/tmp/index.js", entry],
        vec!["-e", entry],
        vec!["/tmp/versions/1/index.js"],
        vec!["/cursor-agent/versions/../index.js"],
    ] {
        let id = identify_sessions(&[session("node", &args)], None, None, None);
        assert_eq!(id.harness.source, Source::Unknown);
    }
    let id = identify_with_hints(&[], None, None, None, &[("CURSOR_AGENT", "1")]);
    assert_eq!(id.harness.value.as_deref(), Some("cursor"));
    assert_eq!(id.harness.source, Source::Inferred);
}

#[test]
fn managed_services_are_independent_of_the_model_and_unrelated_switches() {
    for (exe, args, model) in [
        (
            "agy",
            vec!["--model", "gemini-4-neon-xhigh", "--effort", "high"],
            "gemini-4-neon-xhigh",
        ),
        (
            "agy",
            vec!["-p", "private prompt", "--model", "gemini-3.5-flash"],
            "gemini-3.5-flash",
        ),
        (
            "cursor-agent",
            vec!["-p", "--model", "composer-1", "private prompt"],
            "composer-1",
        ),
        (
            "node",
            vec![
                "--use-system-ca",
                "/cursor-agent/versions/1/index.js",
                "--model=gpt-5",
            ],
            "gpt-5",
        ),
    ] {
        let id = identify_sessions(&[session(exe, &args)], None, None, None);
        assert_eq!(id.model.value.as_deref(), Some(model));
        assert_eq!(id.model.source, Source::Inferred);
        assert_eq!(
            id.provider.value.as_deref(),
            Some(if exe == "agy" { "google" } else { "cursor" })
        );
        assert!(!format!("{id:?}").contains("private"));
    }
    for exe in ["agy", "cursor-agent"] {
        for args in [
            ["--model", "private"],
            ["--model", "auto"],
            ["-m", "gemini-2.5-pro"],
        ] {
            let id = identify_sessions(&[session(exe, &args)], None, None, None);
            assert_eq!(id.model.source, Source::Unknown);
        }
        let id = identify_with_hints(
            &[exe.into()],
            None,
            Some("user"),
            None,
            &[
                ("GOOGLE_GENAI_USE_VERTEXAI", "true"),
                ("CLAUDE_CODE_USE_VERTEX", "1"),
            ],
        );
        assert_eq!(id.provider.source, Source::Inferred);
        assert_eq!(
            id.provider.value.as_deref(),
            Some(if exe == "agy" { "google" } else { "cursor" })
        );
    }
}

#[test]
fn managed_cli_endpoints_are_inferred_only_for_detected_launchers() {
    for (exe, expected) in [("agy", "google"), ("cursor-agent", "cursor")] {
        let id = identify_with_hints(&[exe.into()], None, Some("user"), None, &[]);
        assert_eq!(id.provider.value.as_deref(), Some(expected));
        assert_eq!(id.provider.source, Source::Inferred);
        assert_eq!(id.provider.claim.as_deref(), Some("user"));
    }
    let marker = identify_with_hints(&[], None, None, None, &[("CURSOR_AGENT", "1")]);
    assert_eq!(marker.provider.source, Source::Unknown);
    let declared = identify_with_hints(&[], Some("antigravity"), None, None, &[]);
    assert_eq!(declared.provider.source, Source::Unknown);
}

#[test]
fn managed_cli_custom_endpoints_override_defaults_without_exposing_urls() {
    for (exe, key, url, expected) in [
        (
            "agy",
            "GOOGLE_GEMINI_BASE_URL",
            "https://openrouter.ai/private",
            "openrouter",
        ),
        (
            "agy",
            "GOOGLE_GEMINI_BASE_URL",
            "https://private.invalid",
            "user",
        ),
        (
            "cursor-agent",
            "CURSOR_API_ENDPOINT",
            "https://api2.cursor.sh",
            "cursor",
        ),
        (
            "cursor-agent",
            "CURSOR_API_ENDPOINT",
            "https://private.invalid",
            "user",
        ),
        (
            "cursor-agent",
            "CURSOR_API_ENDPOINT",
            "https://api.openai.com/v1",
            "openai",
        ),
    ] {
        let id = identify_with_hints(&[exe.into()], None, Some("user"), None, &[(key, url)]);
        assert_eq!(id.provider.value.as_deref(), Some(expected));
        assert_eq!(
            id.provider.source,
            if expected == "user" {
                Source::Declared
            } else {
                Source::Inferred
            }
        );
        assert!(!format!("{id:?}").contains("private"));
    }
}

#[test]
fn cursor_launch_endpoint_scopes_provider_inference() {
    for (args, expected) in [
        (vec!["--endpoint=https://api2.cursor.sh"], Some("cursor")),
        (
            vec!["-p", "prompt", "--endpoint", "https://private.invalid"],
            None,
        ),
        (vec!["-p", "prompt", "--", "-e", "private"], Some("cursor")),
        (
            vec!["-e", "https://openrouter.ai/api", "--model", "gpt-5"],
            Some("openrouter"),
        ),
        (vec!["--endpoint", "https://private.invalid"], None),
        (
            vec![
                "--endpoint",
                "https://api2.cursor.sh",
                "--endpoint",
                "https://private.invalid",
            ],
            None,
        ),
        (
            vec!["--", "--endpoint", "https://private.invalid"],
            Some("cursor"),
        ),
    ] {
        let id = identify_sessions(&[session("cursor-agent", &args)], None, None, None);
        assert_eq!(id.provider.value.as_deref(), expected);
        assert!(!format!("{id:?}").contains("private"));
    }
}

#[test]
fn pi_and_t3_launchers_are_recognized_at_the_entrypoint_only() {
    for (exe, args, expected) in [
        ("pi", vec![], "pi"),
        (
            "node",
            vec!["/lib/node_modules/@earendil-works/pi-coding-agent/dist/bundle/cli.js"],
            "pi",
        ),
        (
            "node",
            vec!["/lib/node_modules/@earendil-works/pi-coding-agent/dist/bundle/rpc-entry.js"],
            "pi",
        ),
        ("t3", vec![], "t3code"),
        ("t3code-desktop", vec![], "t3code"),
        ("node", vec!["/lib/node_modules/t3/dist/bin.mjs"], "t3code"),
    ] {
        let id = identify_sessions(&[session(exe, &args)], None, None, None);
        assert_eq!(id.harness.value.as_deref(), Some(expected));
        assert_eq!(id.harness.source, Source::Detected);
        assert_eq!(id.provider.source, Source::Unknown);
    }
    let id = identify_sessions(
        &[session(
            "node",
            &["/tmp/main.js", "/lib/node_modules/t3/dist/bin.mjs"],
        )],
        None,
        None,
        None,
    );
    assert_eq!(id.harness.source, Source::Unknown);
    let nested = identify_sessions(&[session("pi", &[]), session("t3", &[])], None, None, None);
    assert_eq!(nested.harness.value.as_deref(), Some("pi"));
}

#[test]
fn pi_marker_survives_missing_launch_args_without_guessing_provider() {
    let id = identify_with_hints(&[], None, None, None, &[("PI_CODING_AGENT", "true")]);
    assert_eq!(id.harness.value.as_deref(), Some("pi"));
    assert_eq!(id.harness.source, Source::Inferred);
    assert_eq!(id.provider.source, Source::Unknown);
}

#[test]
fn pi_public_options_keep_provider_separate_from_model_vendor() {
    for (args, provider, model) in [
        (
            vec!["--provider", "openai", "--model", "gpt-4o", "-p", "private"],
            Some("openai"),
            "gpt-4o",
        ),
        (
            vec!["--mode", "rpc", "--model", "openai-codex/gpt-5.4:high"],
            Some("openai"),
            "gpt-5.4",
        ),
        (
            vec!["--model", "openrouter/anthropic/claude-sonnet-4-6"],
            Some("openrouter"),
            "anthropic/claude-sonnet-4-6",
        ),
        (
            vec![
                "--provider",
                "openrouter",
                "--model",
                "anthropic/claude-sonnet-4-6",
            ],
            Some("openrouter"),
            "anthropic/claude-sonnet-4-6",
        ),
        (
            vec![
                "--no-session",
                "--model",
                "gemini-2.5-pro",
                "--thinking",
                "low",
            ],
            None,
            "gemini-2.5-pro",
        ),
    ] {
        let id = identify_sessions(&[session("pi", &args)], None, None, None);
        assert_eq!(id.provider.value.as_deref(), provider);
        assert_eq!(id.model.value.as_deref(), Some(model));
        assert_eq!(id.model.source, Source::Inferred);
        assert!(!format!("{id:?}").contains("private"));
    }
}

#[test]
fn pi_and_t3_do_not_expose_unknown_or_ambiguous_routes() {
    for args in [
        vec!["--provider", "openai"],
        vec!["--model", "private/gpt-5"],
        vec![
            "--provider",
            "openai",
            "--provider",
            "google",
            "--model",
            "gpt-5",
        ],
        vec!["--model", "gpt-5", "--model", "gpt-5.4"],
        vec!["--", "--model", "openai/gpt-5"],
        vec![
            "--provider",
            "openai",
            "--model",
            "anthropic/claude-sonnet-4",
        ],
    ] {
        let id = identify_sessions(&[session("pi", &args)], None, Some("user"), None);
        assert_eq!(id.provider.source, Source::Declared);
        assert_eq!(id.model.source, Source::Unknown);
    }
    let id = identify_with_hints(
        &[],
        None,
        None,
        None,
        &[("PI_CODING_AGENT", "true"), ("T3CODE_THREAD_ID", "private")],
    );
    assert_eq!(id.harness.value.as_deref(), Some("pi"));
    let id = identify_with_hints(&[], None, None, None, &[("T3CODE_THREAD_ID", "private")]);
    assert_eq!(id.harness.value.as_deref(), Some("t3code"));
    assert!(!format!("{id:?}").contains("private"));
    let id = identify_sessions(
        &[session(
            "t3",
            &[
                "thread",
                "configure",
                "private",
                "--provider",
                "codex",
                "--model",
                "gpt-5.5",
            ],
        )],
        None,
        None,
        None,
    );
    assert_eq!(id.provider.source, Source::Unknown);
    assert_eq!(id.model.source, Source::Unknown);
}

#[test]
fn google_default_and_cloud_code_override() {
    for (exe, env, expected) in [
        ("gemini", vec![], Some("google")),
        (
            "agy",
            vec![(
                "CLOUD_CODE_URL",
                "https://daily-cloudcode-pa.googleapis.com",
            )],
            Some("google"),
        ),
        (
            "agy",
            vec![("CLOUD_CODE_URL", "https://unknown.invalid")],
            None,
        ),
        (
            "agy",
            vec![("CLOUD_CODE_URL", "https://openrouter.ai")],
            Some("openrouter"),
        ),
    ] {
        assert_eq!(
            identify_with_hints(&[PathBuf::from(exe)], None, None, None, &env)
                .provider
                .value
                .as_deref(),
            expected
        );
    }
}
#[test]
fn expanded_model_ids_are_exact() {
    for (exe, model) in [
        ("gemini", "gemini-2.5-flash-lite"),
        ("claude", "claude-opus-4-5-20251101"),
        ("cursor-agent", "gpt-5.4-mini"),
        ("agy", "gemini-3.1-flash-lite-preview"),
    ] {
        let id = identify_sessions(&[session(exe, &["--model", model])], None, None, None);
        assert_eq!(id.model.value.as_deref(), Some(model));
    }
}

#[test]
fn opencode_session_selection_is_scoped_to_the_shell() {
    let env = [
        ("OPENCODE_SESSION_ID", "one"),
        ("KEYVEIL_OPENCODE_SESSION", "one"),
        ("KEYVEIL_OPENCODE_CALL", "call"),
        ("KEYVEIL_OPENCODE_PROVIDER", "opencode"),
        ("KEYVEIL_OPENCODE_MODEL", "gpt-5.4-mini"),
    ];
    let inv = Invocation::parse(
        &["--impact", "test", "--", "/bin/true"].map(String::from),
        "/tmp".into(),
    )
    .unwrap();
    let launch = [session("opencode", &["-m", "google/gemini-2.5-pro"])];
    let active = identify_context(&launch, &inv, &env);
    assert_eq!(active.provider.value.as_deref(), Some("opencode"));
    assert_eq!(active.model.value.as_deref(), Some("gpt-5.4-mini"));
    let mut other = env;
    other[0].1 = "two";
    assert_eq!(
        identify_context(&launch, &inv, &other)
            .provider
            .value
            .as_deref(),
        Some("google")
    );
    assert_eq!(
        identify_context(&[session("claude", &[])], &inv, &env)
            .provider
            .value
            .as_deref(),
        Some("anthropic")
    );
}
