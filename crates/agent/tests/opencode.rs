use keyveil_agent::{Invocation, identify_context};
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
            "opencode".into(),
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
fn jsonc_layers_inline_and_cli() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("project");
    write(&cwd.join(".git/HEAD"), "ref");
    write(
        &root.path().join(".config/opencode/opencode.json"),
        r#"{"model":"openai/gpt-5"}"#,
    );
    write(
        &cwd.join("opencode.jsonc"),
        "{ // comment\n \"model\": \"anthropic/claude-opus-4-6\", }",
    );
    let id = identify(root.path(), &cwd, &[], &[]);
    assert_eq!(id.model.value.as_deref(), Some("claude-opus-4-6"));
    let id = identify(
        root.path(),
        &cwd,
        &["run", "--model", "opencode/gpt-5"],
        &[(
            "OPENCODE_CONFIG_CONTENT",
            r#"{"model":"google/gemini-2.5-pro"}"#,
        )],
    );
    assert_eq!(id.model.value.as_deref(), Some("gpt-5"));
    assert_eq!(id.provider.value.as_deref(), Some("opencode"));
}
#[test]
fn provider_alias_routes_without_leaking_custom_model() {
    let root = tempfile::tempdir().unwrap();
    let id = identify(
        root.path(),
        root.path(),
        &[],
        &[(
            "OPENCODE_CONFIG_CONTENT",
            r#"{"model":"private/team-secret","provider":{"private":{"options":{"baseURL":"https://openrouter.ai/api/v1"}}}}"#,
        )],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
    assert!(id.model.value.is_none());
}
#[test]
fn unknown_endpoint_overrides_builtin_and_model_alias_is_resolved() {
    let root = tempfile::tempdir().unwrap();
    let id = identify(
        root.path(),
        root.path(),
        &["-m", "openai/team"],
        &[(
            "OPENCODE_CONFIG_CONTENT",
            r#"{"provider":{"openai":{"options":{"baseURL":"https://private.invalid"},"models":{"team":{"id":"gpt-5"}}}}}"#,
        )],
    );
    assert!(id.provider.value.is_none());
    assert_eq!(id.model.value.as_deref(), Some("gpt-5"));
}
#[test]
fn prompts_duplicates_and_malformed_configuration_do_not_infer() {
    let root = tempfile::tempdir().unwrap();
    for args in [
        vec!["run", "--", "--model", "openai/gpt-5"],
        vec!["--model", "openai/gpt-5", "-m", "anthropic/claude-opus-4-6"],
    ] {
        let id = identify(root.path(), root.path(), &args, &[]);
        assert!(id.model.value.is_none());
    }
    let id = identify(
        root.path(),
        root.path(),
        &[],
        &[("OPENCODE_CONFIG_CONTENT", "{broken")],
    );
    assert!(id.provider.value.is_none());
}
#[test]
fn custom_directory_and_inline_override_project_configuration() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("project");
    let custom = root.path().join("custom");
    write(&cwd.join(".git/HEAD"), "ref");
    write(&cwd.join("opencode.json"), r#"{"model":"openai/gpt-5"}"#);
    write(
        &cwd.join(".opencode/opencode.json"),
        r#"{"model":"anthropic/claude-opus-4-6"}"#,
    );
    write(
        &custom.join("opencode.jsonc"),
        r#"{/* https://inside-comment */ "model":"google/gemini-2.5-pro",}"#,
    );
    let id = identify(
        root.path(),
        &cwd,
        &[],
        &[("OPENCODE_CONFIG_DIR", custom.to_str().unwrap())],
    );
    assert_eq!(id.model.value.as_deref(), Some("gemini-2.5-pro"));
    let id = identify(
        root.path(),
        &cwd,
        &[],
        &[
            ("OPENCODE_CONFIG_DIR", custom.to_str().unwrap()),
            ("OPENCODE_CONFIG_CONTENT", r#"{"model":"opencode/gpt-5"}"#),
        ],
    );
    assert_eq!(id.provider.value.as_deref(), Some("opencode"));
}
#[test]
fn jsonc_preserves_urls_and_disabled_project_config() {
    let root = tempfile::tempdir().unwrap();
    let cwd = root.path().join("project");
    write(
        &cwd.join("opencode.json"),
        r#"{"model":"anthropic/claude-opus-4-6"}"#,
    );
    write(
        &root.path().join(".config/opencode/opencode.jsonc"),
        r#"{"model":"openai/gpt-5", "provider":{"openai":{"options":{"baseURL":"https://openrouter.ai/api/v1"}}},}"#,
    );
    let id = identify(
        root.path(),
        &cwd,
        &[],
        &[("OPENCODE_DISABLE_PROJECT_CONFIG", "true")],
    );
    assert_eq!(id.model.value.as_deref(), Some("gpt-5"));
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
}

#[test]
fn truncated_comment_cannot_crash_identification() {
    let root = tempfile::tempdir().unwrap();
    let id = identify(
        root.path(),
        root.path(),
        &["-m", "openai/gpt-5"],
        &[("OPENCODE_CONFIG_CONTENT", "{}/*")],
    );
    assert!(id.provider.value.is_none());
}

#[test]
fn v2_explicit_model_and_per_model_route_override() {
    let root = tempfile::tempdir().unwrap();
    let content = r#"{
      "model":{"providerID":"openai","model":"alias","variant":"fast"},
      "providers":{"openai":{"settings":{"baseURL":"https://private.invalid"},
        "models":{"alias":{"modelID":"gpt-6.1-terra","settings":{"baseURL":"https://opencode.ai/zen/v1"}}}}}
    }"#;
    let env = [("OPENCODE_CONFIG_CONTENT", content)];
    let id = identify(root.path(), root.path(), &[], &env);
    assert_eq!(id.provider.value.as_deref(), Some("opencode"));
    assert_eq!(id.model.value.as_deref(), Some("gpt-6.1-terra"));
    let id = identify(root.path(), root.path(), &["-m", "openai/gpt-5#fast"], &env);
    assert_eq!(id.provider.value, None);
    assert_eq!(id.model.value.as_deref(), Some("gpt-5"));
}

#[test]
fn standalone_run_keeps_model_separate_from_the_api_service() {
    let root = tempfile::tempdir().unwrap();
    for (route, service, model) in [
        (
            "opencode/mimo-v2.6-flash-free",
            "opencode",
            "mimo-v2.6-flash-free",
        ),
        ("moonshotai/kimi-k3", "moonshotai", "kimi-k3"),
        ("opencode/kimi-k2.5-free", "opencode", "kimi-k2.5-free"),
        ("opencode-go/kimi-k3.2-flash", "opencode", "kimi-k3.2-flash"),
        (
            "kimi-code-plan-global/kimi-for-coding",
            "moonshotai",
            "kimi-for-coding",
        ),
        (
            "opencode/deepseek-v4.1-flash-free",
            "opencode",
            "deepseek-v4.1-flash-free",
        ),
        (
            "deepseek/deepseek-v4-flash",
            "deepseek",
            "deepseek-v4-flash",
        ),
        (
            "openrouter/deepseek/deepseek-v4-flash",
            "openrouter",
            "deepseek/deepseek-v4-flash",
        ),
    ] {
        let identity = identify(
            root.path(),
            root.path(),
            &[
                "run",
                "--standalone",
                "--auto",
                "--format",
                "json",
                "-m",
                route,
                "prompt",
            ],
            &[],
        );
        assert_eq!(identity.provider.value.as_deref(), Some(service));
        assert_eq!(identity.model.value.as_deref(), Some(model));
    }
}
