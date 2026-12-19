use keyveil_agent::{Invocation, identify_context};

fn configured(global: &str, local: &str, models: &str, args: &[&str]) -> keyveil_agent::Identity {
    let root = tempfile::tempdir().unwrap();
    let agent = root.path().join("agent");
    let cwd = root.path().join("project");
    std::fs::create_dir_all(&agent).unwrap();
    std::fs::create_dir_all(cwd.join(".pi")).unwrap();
    std::fs::write(agent.join("settings.json"), global).unwrap();
    std::fs::write(agent.join("models.json"), models).unwrap();
    std::fs::write(cwd.join(".pi/settings.json"), local).unwrap();
    let inv = Invocation {
        plan: None,
        impact: "test".into(),
        executable: "/bin/true".into(),
        arguments: vec![],
        cwd,
        harness: None,
        provider: None,
        model: None,
    };
    identify_context(
        &[("/bin/pi".into(), args.iter().map(|s| (*s).into()).collect())],
        &inv,
        &[("PI_CODING_AGENT_DIR", agent.to_str().unwrap())],
    )
}

#[test]
fn project_settings_override_global_and_cli_overrides_project() {
    let global = r#"{"defaultProvider":"openai","defaultModel":"gpt-5"}"#;
    let local = r#"{"defaultProvider":"anthropic","defaultModel":"claude-opus-4-6"}"#;
    let id = configured(global, local, "{}", &[]);
    assert_eq!(id.provider.value.as_deref(), Some("anthropic"));
    assert_eq!(id.model.value.as_deref(), Some("claude-opus-4-6"));
    let id = configured(
        global,
        local,
        "{}",
        &["--provider", "openai", "--model", "gpt-5.5:high"],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openai"));
    assert_eq!(id.model.value.as_deref(), Some("gpt-5.5"));
}

#[test]
fn models_json_endpoint_overrides_builtin_provider() {
    let settings = r#"{"defaultProvider":"openai","defaultModel":"gpt-5.5"}"#;
    let id = configured(
        settings,
        "{}",
        r#"{"providers":{"openai":{"baseUrl":"https://openrouter.ai/api/v1","apiKey":"secret-canary"}}}"#,
        &[],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
    assert!(!format!("{id:?}").contains("secret-canary"));
    let id = configured(
        settings,
        "{}",
        r#"{"providers":{"openai":{"baseUrl":"http://localhost:1234/v1"}}}"#,
        &[],
    );
    assert_eq!(id.provider.value, None);
}

#[test]
fn selected_model_endpoint_precedes_provider_endpoint() {
    let id = configured(
        r#"{"defaultProvider":"team","defaultModel":"gpt-5.5"}"#,
        "{}",
        r#"{"providers":{"team":{"baseUrl":"https://api.anthropic.com","models":[{"id":"gpt-5.5","baseUrl":"https://api.openai.com/v1"}]}}}"#,
        &[],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openai"));
}

#[test]
fn private_model_names_and_credential_flags_do_not_escape() {
    let id = configured(
        "{}",
        "{}",
        "{}",
        &[
            "--api-key",
            "secret-canary",
            "--provider",
            "openai",
            "--model",
            "private-canary",
        ],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openai"));
    assert_eq!(id.model.value, None);
    assert!(!format!("{id:?}").contains("canary"));
}

#[test]
fn provider_qualified_model_and_thinking_suffix_are_supported() {
    let id = configured(
        "{}",
        "{}",
        "{}",
        &["--model", "openrouter/anthropic/claude-opus-4-6:high"],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
    assert_eq!(id.model.value.as_deref(), Some("anthropic/claude-opus-4-6"));
}

#[test]
fn active_session_metadata_overrides_launch_and_settings() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(
        root.path().join("settings.json"),
        r#"{"defaultProvider":"anthropic","defaultModel":"claude-opus-4-6"}"#,
    )
    .unwrap();
    std::fs::write(
        root.path().join("models.json"),
        r#"{"providers":{"openai":{"baseUrl":"https://openrouter.ai/api/v1"}}}"#,
    )
    .unwrap();
    let inv = Invocation {
        plan: None,
        impact: "test".into(),
        executable: "/bin/true".into(),
        arguments: vec![],
        cwd: root.path().into(),
        harness: None,
        provider: None,
        model: None,
    };
    let env = [
        ("PI_CODING_AGENT_DIR", root.path().to_str().unwrap()),
        ("PI_SESSION_ID", "private-session"),
        ("PI_PROVIDER", "openai"),
        ("PI_MODEL", "gpt-5.5"),
    ];
    let id = identify_context(&[("/bin/pi".into(), vec!["--resume".into()])], &inv, &env);
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
    assert_eq!(id.model.value.as_deref(), Some("gpt-5.5"));
    assert!(!format!("{id:?}").contains("private-session"));
    std::fs::write(root.path().join("models.json"), "{").unwrap();
    let id = identify_context(&[("/bin/pi".into(), vec![])], &inv, &env);
    assert_eq!(id.provider.value, None);
    assert_eq!(id.model.value.as_deref(), Some("gpt-5.5"));
}

#[test]
fn qualified_cli_model_overrides_default_provider_even_after_message() {
    let id = configured(
        r#"{"defaultProvider":"anthropic","defaultModel":"claude-opus-4-6"}"#,
        "{}",
        "{}",
        &["private-message", "--model", "openai/gpt-5.5"],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openai"));
    assert_eq!(id.model.value.as_deref(), Some("gpt-5.5"));
}

#[test]
fn saved_sessions_and_duplicate_routing_options_do_not_guess() {
    for args in [
        vec!["--session", "private-path"],
        vec!["--resume"],
        vec![
            "--provider",
            "openai",
            "--provider",
            "google",
            "--model",
            "gpt-5.5",
        ],
    ] {
        let id = configured(
            r#"{"defaultProvider":"openai","defaultModel":"gpt-5.5"}"#,
            "{}",
            "{}",
            &args,
        );
        assert_eq!(id.provider.value, None);
        assert_eq!(id.model.value, None);
    }
}
