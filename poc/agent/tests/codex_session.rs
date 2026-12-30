//! Run from a Codex session using its standard OpenAI route. Never launches sudo.
use keyveil_agent::{Invocation, Source, identify_current};

#[test]
#[ignore = "requires a live Codex ancestor with the standard OpenAI route"]
fn codex_session_infers_openai_without_a_declared_identity() {
    let request = Invocation::parse(
        &["--impact", "identity probe", "--", "/bin/true"].map(String::from),
        std::env::current_dir().unwrap(),
    )
    .unwrap();
    let identity = identify_current(&request, &Default::default());
    assert_eq!(identity.harness.value.as_deref(), Some("codex"));
    assert_eq!(identity.harness.source, Source::Detected);
    assert_eq!(identity.provider.value.as_deref(), Some("openai"));
    assert_eq!(identity.provider.source, Source::Inferred);
    assert!(identity.provider.claim.is_none());
}
