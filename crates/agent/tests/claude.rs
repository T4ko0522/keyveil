use keyveil_agent::{Invocation, Source, identify_context};
use std::path::Path;
fn identify(
    home: &Path,
    cwd: &Path,
    args: &[&str],
    env: &[(&str, &str)],
) -> keyveil_agent::Identity {
    let inv = Invocation::parse(
        &["--impact", "test", "--", "/bin/true"].map(String::from),
        cwd.into(),
    )
    .unwrap();
    let mut environment = vec![("HOME", home.to_str().unwrap())];
    environment.extend_from_slice(env);
    identify_context(
        &[(
            "claude".into(),
            args.iter().map(|v| v.to_string()).collect(),
        )],
        &inv,
        &environment,
    )
}
fn write(path: &Path, value: &str) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, value).unwrap();
}
#[test]
fn settings_layers_override_environment_and_cli_model_wins() {
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    let cwd = root.path().join("project");
    write(&cwd.join(".git/HEAD"), "ref");
    write(
        &home.join(".claude/settings.json"),
        r#"{"model":"sonnet","env":{"ANTHROPIC_BASE_URL":"https://api.openai.com"}}"#,
    );
    write(
        &cwd.join(".claude/settings.json"),
        r#"{"model":"opus","env":{"ANTHROPIC_BASE_URL":"https://openrouter.ai/api/v1"}}"#,
    );
    let id = identify(
        &home,
        &cwd,
        &["--model", "haiku"],
        &[("ANTHROPIC_BASE_URL", "https://private.invalid")],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
    assert_eq!(id.model.value.as_deref(), Some("haiku"));
    assert_eq!(id.provider.source, Source::Inferred);
}
#[test]
fn local_inline_and_empty_overrides_are_resolved() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("project");
    std::fs::create_dir(&cwd).unwrap();
    write(
        &cwd.join(".claude/settings.local.json"),
        r#"{"env":{"ANTHROPIC_BASE_URL":"https://private.invalid"}}"#,
    );
    let id = identify(
        root.path(),
        &cwd,
        &[
            "--settings",
            r#"{"model":"sonnet","env":{"ANTHROPIC_BASE_URL":""}}"#,
        ],
        &[],
    );
    assert_eq!(id.provider.value.as_deref(), Some("anthropic"));
    assert_eq!(id.model.value.as_deref(), Some("sonnet"));
    assert!(!format!("{id:?}").contains("private"));
}
#[test]
fn cloud_routing_sources_and_unknown_endpoints_are_not_defaulted() {
    let root = tempfile::tempdir().unwrap();
    for (env, expected) in [
        (vec![("CLAUDE_CODE_USE_BEDROCK", "1")], Some("bedrock")),
        (vec![("CLAUDE_CODE_USE_VERTEX", "true")], Some("vertex")),
        (vec![("CLAUDE_CODE_USE_FOUNDRY", "1")], Some("azure")),
        (
            vec![
                ("CLAUDE_CODE_USE_VERTEX", "1"),
                ("CLAUDE_CODE_USE_BEDROCK", "1"),
            ],
            None,
        ),
        (
            vec![("ANTHROPIC_BASE_URL", "https://private.invalid")],
            None,
        ),
    ] {
        let id = identify(root.path(), root.path(), &[], &env);
        assert_eq!(id.provider.value.as_deref(), expected);
    }
}
#[test]
fn settings_sources_and_relative_settings_paths_are_supported() {
    let root = tempfile::tempdir().unwrap();
    write(
        &root.path().join(".claude/settings.json"),
        r#"{"env":{"ANTHROPIC_BASE_URL":"https://private.invalid"}}"#,
    );
    write(
        &root.path().join("extra.json"),
        r#"{"model":"opus","env":{"ANTHROPIC_BASE_URL":"https://api.anthropic.com"}}"#,
    );
    let id = identify(
        root.path(),
        root.path(),
        &["--settings-sources", "", "--settings", "extra.json"],
        &[],
    );
    assert_eq!(id.provider.value.as_deref(), Some("anthropic"));
    assert_eq!(id.model.value.as_deref(), Some("opus"));
}
#[test]
fn standard_anthropic_and_invalid_configuration_preserve_unknowns() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(
        identify(root.path(), root.path(), &[], &[])
            .provider
            .value
            .as_deref(),
        Some("anthropic")
    );
    write(&root.path().join(".claude/settings.json"), "{invalid");
    let id = identify(root.path(), root.path(), &[], &[]);
    assert_eq!(id.provider.source, Source::Unknown);
    assert_eq!(id.model.source, Source::Unknown);
}

#[test]
fn root_local_settings_win_over_legacy_subdirectory_settings() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("repo");
    let cwd = project.join("src");
    std::fs::create_dir_all(&cwd).unwrap();
    write(&project.join(".git/HEAD"), "ref");
    write(
        &cwd.join(".claude/settings.local.json"),
        r#"{"model":"haiku","env":{"ANTHROPIC_BASE_URL":"https://api.openai.com"}}"#,
    );
    write(
        &project.join(".claude/settings.local.json"),
        r#"{"model":"sonnet","env":{"ANTHROPIC_BASE_URL":"https://openrouter.ai"}}"#,
    );
    let id = identify(root.path(), &cwd, &[], &[]);
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
    assert_eq!(id.model.value.as_deref(), Some("sonnet"));
}

#[test]
fn settings_environment_model_overrides_top_level_and_skips_credentials() {
    let root = tempfile::tempdir().unwrap();
    write(
        &root.path().join(".claude/settings.json"),
        r#"{"model":"sonnet","env":{"ANTHROPIC_MODEL":"opus","ANTHROPIC_API_KEY":{"private":"ignored"}}}"#,
    );
    let id = identify(
        root.path(),
        root.path(),
        &[],
        &[("ANTHROPIC_MODEL", "haiku")],
    );
    assert_eq!(id.model.value.as_deref(), Some("opus"));
    assert!(!format!("{id:?}").contains("private"));
}

#[test]
fn unknown_flags_or_unparsed_settings_do_not_guess_a_provider() {
    let root = tempfile::tempdir().unwrap();
    for args in [
        vec!["--settings", "missing.json"],
        vec!["--settings", "{invalid"],
        vec!["--settings-sources", "unknown"],
        vec![
            "prompt",
            "--settings",
            r#"{"env":{"ANTHROPIC_BASE_URL":"https://private.invalid"}}"#,
        ],
    ] {
        let id = identify(root.path(), root.path(), &args, &[]);
        assert_eq!(id.provider.source, Source::Unknown);
    }
}
