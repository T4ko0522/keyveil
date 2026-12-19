use crate::{now_ms, request_id};
use keyveil_agent::{Identity, IdentityField, Invocation, Source};
use keyveil_core::{Theme, japanese};
use keyveil_daemon::{Client, Command, Event, Kind};
use keyveil_history::Reason;
use keyveil_overlay::{OverlayState, Scene, ui};
use std::{
    env,
    io::Read,
    path::PathBuf,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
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
    let command = inv
        .sudo_arguments(cache)
        .iter()
        .map(|a| format!("{a:?}"))
        .collect::<Vec<_>>()
        .join(" ");
    let disabled = if ja {
        "特権実行は無効です"
    } else {
        "Privileged execution disabled"
    };
    state.command = format!("sudo {command}");
    state.sources = Some((harness, provider));
    state.details = format!("{disabled}\n{}\n{:?}", inv.impact.escape_debug(), inv.cwd);
    state
}
pub fn notification(theme: Theme, output: Option<String>) -> u8 {
    let mut state = OverlayState::new(Scene::Touch);
    state.theme = theme;
    state.japanese = japanese();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = std::io::stdin().read(&mut [0]);
        let _ = tx.send(());
    });
    match show(request_id(), state, output, Some(rx)) {
        Reason::User => 0,
        _ => 1,
    }
}
pub fn show(
    id: String,
    state: OverlayState,
    output: Option<String>,
    end: Option<mpsc::Receiver<()>>,
) -> Reason {
    let Some(root) = env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
    else {
        return Reason::Unavailable;
    };
    let Ok(mut client) = Client::connect(&root.join("keyveil/daemon.sock")) else {
        return Reason::Unavailable;
    };
    let kind = if end.is_some() {
        Kind::Notification
    } else {
        Kind::AgentSudo
    };
    let deadline_ms = now_ms() + 120_000;
    let mut cmd = Command::Request {
        id: id.clone(),
        kind,
        deadline_ms,
    };
    loop {
        if now_ms() >= deadline_ms {
            return Reason::Deadline;
        }
        if end.as_ref().is_some_and(|r| r.try_recv().is_ok()) {
            return Reason::User;
        }
        match client.send(&cmd) {
            Ok(Event::Granted { id: owner }) if owner == id => break,
            Ok(Event::Queued) => {
                thread::sleep(Duration::from_millis(50));
                cmd = Command::Poll
            }
            Ok(Event::Rejected) => return Reason::Rejected,
            _ => return Reason::LeaseLost,
        }
    }
    let (done, finished) = mpsc::channel();
    let result = ui::launch(state, output, move |handle, app| {
        thread::spawn(move || {
            let (tx, rx) = mpsc::channel();
            let started = Instant::now();
            let mut feedback = false;
            let mut flow = DisplayFlow::default();
            let reason = loop {
                if now_ms() >= deadline_ms {
                    break Reason::Deadline;
                }
                if end.as_ref().is_some_and(|r| r.try_recv().is_ok()) {
                    handle.update(|s, _| s.event(keyveil_overlay::Event::Close));
                }
                if !matches!(client.send(&Command::Poll),Ok(Event::Granted{id:ref owner}) if owner==&id)
                {
                    break Reason::LeaseLost;
                }
                let close = tx.clone();
                handle.update_if(move |s, _| {
                    if ui::finished(s) {
                        let _ = close.send(Reason::User);
                    }
                    false
                });
                if kind == Kind::AgentSudo
                    && !feedback
                    && started.elapsed() >= Duration::from_millis(500)
                {
                    feedback = true;
                    let reply = tx.clone();
                    handle.after_presented(move |s, outcome, _| {
                        if s.closed {
                            return;
                        }
                        let reason = if !s.collapsed
                            && matches!(outcome, ui::PresentedOutcome::Presented(Some(_)))
                        {
                            Reason::Unverified
                        } else {
                            Reason::Unavailable
                        };
                        let _ = reply.send(reason);
                    });
                }
                if let Ok(reason) = rx.recv_timeout(Duration::from_millis(50)) {
                    if let Some(reason) = flow.observe(reason) {
                        break reason;
                    }
                    handle.update(move |s, _| {
                        s.scene = Scene::Error;
                    });
                }
                if kind == Kind::AgentSudo
                    && flow.observed.is_none()
                    && started.elapsed() > Duration::from_secs(5)
                {
                    break Reason::Unavailable;
                }
            };
            handle.close();
            app.quit();
            let _ = done.send((flow.observed.unwrap_or(reason), client, id));
        });
    });
    if result.is_err() {
        return Reason::Unavailable;
    }
    if let Ok((reason, mut client, id)) = finished.recv_timeout(Duration::from_secs(2)) {
        let _ = client.send(&Command::Release { id });
        reason
    } else {
        Reason::Unavailable
    }
}

#[derive(Default)]
struct DisplayFlow {
    observed: Option<Reason>,
}
impl DisplayFlow {
    fn observe(&mut self, event: Reason) -> Option<Reason> {
        if event == Reason::User {
            return Some(self.observed.unwrap_or(event));
        }
        self.observed.get_or_insert(event);
        None
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dismissing_a_result_preserves_the_observation() {
        let mut flow = DisplayFlow::default();
        assert_eq!(flow.observe(Reason::Unavailable), None);
        assert_eq!(flow.observe(Reason::User), Some(Reason::Unavailable));
        assert_eq!(
            DisplayFlow::default().observe(Reason::User),
            Some(Reason::User)
        );
    }
}

#[cfg(test)]
mod identity_tests {
    use super::*;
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
