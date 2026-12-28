#[cfg(test)]
mod lease;
mod local;
pub(crate) use local::broker::server;
pub(crate) use local::show;
#[cfg(test)]
mod regression;
pub(crate) mod review;
mod snapshot;
mod status;
mod touch;
use crate::request_id;
use keyveil_agent::{Identity, IdentityField, Invocation, Source};
use keyveil_core::{Theme, japanese};
use keyveil_daemon::Kind;
use keyveil_overlay::{OverlayState, Scene};
use std::{io::Read, sync::mpsc, thread};
pub fn agent(inv: &Invocation, identity: &Identity, cache: bool, theme: Theme) -> OverlayState {
    let mut state = OverlayState::new(Scene::Agent);
    let ja = japanese();
    state.japanese = ja;
    state.theme = theme;
    let label = |field: &IdentityField, fallback: &str| {
        let value = field.value.as_deref().unwrap_or(fallback);
        let prefix = match (field.source, ja) {
            (Source::Declared, true) => "申告 ",
            (Source::Declared, false) => "claimed ",
            _ => "",
        };
        keyveil_overlay::SourceLabel {
            name: value.escape_debug().to_string(),
            prefix,
        }
    };
    let harness = label(
        &identity.harness,
        if ja {
            "エージェント不明"
        } else {
            "Unknown agent"
        },
    );
    let provider = label(&identity.provider, "?");
    let model = label(
        &identity.model,
        if ja {
            "モデル不明"
        } else {
            "Unknown model"
        },
    );
    state.heading = Some(format!("{}{}", model.prefix, model.name));
    state.model_id = identity.model.value.clone();
    state.command = review::command(inv, cache, &mut state.warnings);
    if cache {
        state.scene = Scene::Countdown;
    }
    state.sources = Some((harness, provider));
    state.details = inv.impact.escape_debug().to_string();
    let path = format!("{:?}", inv.cwd);
    state.directory = Some(
        path.strip_prefix('"')
            .and_then(|path| path.strip_suffix('"'))
            .unwrap_or(&path)
            .to_owned(),
    );
    state
}
pub enum TouchSource {
    WaitingFile,
    OpenPgp,
    Selection(String),
}

pub fn notification(theme: Theme, output: keyveil_core::Overlay, source: TouchSource) -> u8 {
    let mut state = OverlayState::new(Scene::Touch);
    state.theme = theme;
    state.japanese = japanese();
    let (tx, rx) = mpsc::channel();
    let (id, kind) = match &source {
        TouchSource::OpenPgp => {
            state.heading = Some(if state.japanese {
                "OpenPGP · タッチ待ちの可能性".into()
            } else {
                "OpenPGP · Touch may be required".into()
            });
            (request_id(), Kind::Touch)
        }
        TouchSource::WaitingFile => (request_id(), Kind::Notification),
        TouchSource::Selection(id) => (id.clone(), Kind::Notification),
    };
    thread::spawn(move || {
        let mut input = std::io::stdin().lock();
        if matches!(source, TouchSource::WaitingFile) && touch::waiting_finished(&mut input) {
            let _ = tx.send(keyveil_overlay::Event::WaitingFinished);
            return;
        }
        if let TouchSource::Selection(id) = source {
            if touch::confirmed(input, &id) {
                let _ = tx.send(keyveil_overlay::Event::TouchConfirmed);
                return;
            }
        } else if matches!(source, TouchSource::OpenPgp) {
            let _ = input.read(&mut [0]);
        }
        let _ = tx.send(keyveil_overlay::Event::Close);
    });
    touch::show(id, kind, state, output, rx)
}

#[cfg(test)]
mod identity_tests {
    use super::*;
    #[test]
    fn cache_countdown_is_visible_on_first_frame() {
        let inv = Invocation::parse(
            &["--impact", "test", "--", "/bin/true"].map(String::from),
            "/tmp".into(),
        )
        .unwrap();
        let identity = keyveil_agent::identify(&[], None, None, None);
        let state = agent(&inv, &identity, true, Theme::default());
        assert_eq!(state.scene, Scene::Countdown);
        assert_eq!(state.details, "test");
        assert_eq!(state.directory.as_deref(), Some("/tmp"));
        assert!(!state.command.contains("-k"));
    }

    #[test]
    fn directory_keeps_control_characters_and_invalid_utf8_literal() {
        use std::{ffi::OsString, os::unix::ffi::OsStringExt};
        for (path, expected) in [
            (OsString::from("/tmp/two words"), "/tmp/two words"),
            (OsString::from("/tmp/line\nend"), r"/tmp/line\nend"),
            (
                OsString::from_vec(b"/tmp/invalid\xff".to_vec()),
                r"/tmp/invalid\xFF",
            ),
        ] {
            let inv = Invocation::parse(
                &["--impact", "test", "--", "/bin/true"].map(String::from),
                path.into(),
            )
            .unwrap();
            let identity = keyveil_agent::identify(&[], None, None, None);
            let state = agent(&inv, &identity, false, Theme::default());
            assert_eq!(state.directory.as_deref(), Some(expected));
        }
    }
    #[test]
    fn inferred_names_are_displayed_without_provenance_labels() {
        let inv = Invocation::parse(
            &["--impact", "test", "--", "/bin/echo"].map(String::from),
            "/tmp".into(),
        )
        .unwrap();
        let mut identity = keyveil_agent::identify_sessions(
            &[(
                "codex".into(),
                vec!["--model".into(), "gpt-6.3-astra".into()],
            )],
            None,
            None,
            None,
        );
        identity.harness.source = Source::Inferred;
        let state = agent(&inv, &identity, false, Theme::default());
        let (harness, provider) = state.sources.unwrap();
        assert_eq!(harness.prefix, "");
        assert_eq!(provider.prefix, "");
        assert_eq!(state.heading.as_deref(), Some("gpt-6.3-astra"));
    }

    #[test]
    fn long_harness_does_not_hide_model_or_provenance() {
        let inv = Invocation::parse(
            &["--impact", "test", "--", "/bin/echo", ""].map(String::from),
            "/tmp".into(),
        )
        .unwrap();
        let identity = keyveil_agent::identify(
            &[],
            Some("a-very-long-harness-name-that-cannot-fit"),
            Some("provider"),
            Some("model-123-with-a-long-version-name"),
        );
        let state = agent(&inv, &identity, false, Theme::default());
        let heading = state.heading.unwrap();
        assert!(heading.ends_with("model-123-with-a-long-version-name"));
        assert!(heading.contains(if state.japanese { "申告" } else { "claimed" }));
        let (harness, provider) = state.sources.unwrap();
        let prefix = if state.japanese {
            "申告 "
        } else {
            "claimed "
        };
        assert_eq!(harness.name, "a-very-long-harness-name-that-cannot-fit");
        assert_eq!(provider.name, "provider");
        assert_eq!(harness.prefix, prefix);
        assert_eq!(provider.prefix, prefix);
        assert!(!state.details.contains("/bin/echo"));
        assert!(state.command.contains("\"/bin/echo\" \"\""));
    }
}
