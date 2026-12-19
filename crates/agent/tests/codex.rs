use keyveil_agent::{Source, identify_sessions, identify_with_hints};

#[test]
fn standard_codex_app_server_infers_openai_without_a_model_flag() {
    let id = identify_sessions(
        &[(
            "/bin/codex".into(),
            vec!["app-server".into(), "--analytics-default-enabled".into()],
        )],
        None,
        Some("claimed"),
        None,
    );
    assert_eq!(id.provider.value.as_deref(), Some("openai"));
    assert_eq!(id.provider.source, Source::Inferred);
    assert_eq!(id.provider.claim.as_deref(), Some("claimed"));
    assert_eq!(id.model.source, Source::Unknown);
}

fn configured(contents: &str) -> keyveil_agent::Identity {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("config.toml"), contents).unwrap();
    identify_with_hints(
        &["/bin/codex".into()],
        None,
        None,
        None,
        &[("CODEX_HOME", home.path().to_str().unwrap())],
    )
}

#[test]
fn configured_provider_uses_its_endpoint_and_keeps_only_public_model_ids() {
    let id = configured(
        r#"model = "gpt-6.3-astra"
model_provider = "private"
[model_providers.private]
base_url = "https://openrouter.ai/api/v1"
env_key = "private"
"#,
    );
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
    assert_eq!(id.model.value.as_deref(), Some("gpt-6.3-astra"));
    assert_eq!(id.model.source, Source::Inferred);
    assert!(!format!("{id:?}").contains("private"));
}

#[test]
fn desktop_overrides_select_only_the_active_provider_before_the_separator() {
    let args = [
        "-c",
        "features.example=true",
        "app-server",
        "--analytics-default-enabled",
        "-c",
        "model_provider=team.proxy",
        "--config=model_providers.'team.proxy'.base_url=\"https://openrouter.ai/api/v1\"",
        "-c",
        "model='gpt-5.5'",
        "--",
        "-c",
        "model_provider=openai",
    ]
    .map(String::from);
    let id = identify_sessions(&[("codex".into(), args.to_vec())], None, None, None);
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
    assert_eq!(id.model.value.as_deref(), Some("gpt-5.5"));
}

#[test]
fn unknown_routes_and_invalid_settings_never_default_to_openai() {
    for value in [
        "model_provider='private'",
        "openai_base_url='https://api.openai.com.private'",
        "model='private'\n[invalid",
    ] {
        let id = configured(value);
        assert_eq!(id.provider.source, Source::Unknown);
        assert!(!format!("{id:?}").contains("private"));
    }
    let id = identify_with_hints(
        &["codex".into()],
        None,
        None,
        None,
        &[("OPENAI_BASE_URL", "https://openrouter.ai/api/v1")],
    );
    assert_eq!(id.provider.value.as_deref(), Some("openrouter"));
}

#[test]
fn unparsed_trailing_overrides_cannot_be_mistaken_for_defaults() {
    let args = ["exec", "prompt", "-c", "model_provider=private"].map(String::from);
    let id = identify_sessions(&[("codex".into(), args.to_vec())], None, None, None);
    assert_eq!(id.provider.source, Source::Unknown);
}

#[test]
fn desktop_app_server_preserves_configured_model_with_unrelated_overrides() {
    let home = tempfile::tempdir().unwrap();
    std::fs::write(home.path().join("config.toml"), "model='gpt-5.5'").unwrap();
    let invocation = keyveil_agent::Invocation::parse(
        &["--impact", "test", "--", "/bin/echo"].map(String::from),
        home.path().into(),
    )
    .unwrap();
    let args = [
        "app-server",
        "--analytics-default-enabled",
        "-c",
        "model_reasoning_effort=high",
        "--config=features.example=true",
    ]
    .map(String::from);
    let id = keyveil_agent::identify_context(
        &[("/bin/codex".into(), args.to_vec())],
        &invocation,
        &[("CODEX_HOME", home.path().to_str().unwrap())],
    );
    assert_eq!(id.harness.value.as_deref(), Some("codex"));
    assert_eq!(id.provider.value.as_deref(), Some("openai"));
    assert_eq!(id.provider.source, Source::Inferred);
    assert_eq!(id.model.value.as_deref(), Some("gpt-5.5"));
    assert_eq!(id.model.source, Source::Inferred);
}
