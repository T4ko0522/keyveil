mod lease;
#[cfg(test)]
mod regression;
pub(crate) mod review;
mod snapshot;
mod status;
mod touch;
use crate::execution::{Execution, Report};
use crate::{now_ms, request_id};
use keyveil_agent::{Identity, IdentityField, Invocation, Source};
use keyveil_core::{Theme, japanese};
use keyveil_daemon::{Client, Command, Event, Kind};
use keyveil_history::Reason;
use keyveil_overlay::{OverlayState, Scene, ui};
use std::{
    io::Read,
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
    match show(id, state, output, Request::Notification(rx, kind)).reason {
        Some(Reason::User) => 0,
        _ => 1,
    }
}
pub enum Request {
    Notification(mpsc::Receiver<keyveil_overlay::Event>, Kind),
    Sudo(Box<Execution>),
}

struct Snapshot {
    closed: bool,
    finished: bool,
    held: bool,
    generation: u64,
    permit: keyveil_overlay::LaunchPermit,
    visible: bool,
}

fn dismiss(
    request: &mut Request,
    completed: &mut Option<Report>,
    closed: bool,
    finished: bool,
) -> bool {
    if closed && completed.is_none() {
        *completed = Some(match request {
            Request::Notification(..) => Report::interrupted(Reason::User, true),
            Request::Sudo(exec) => exec.stop(Reason::User),
        });
    }
    finished
}

#[derive(Default)]
struct ResultPresentation {
    running_since: Option<Instant>,
    pending: Option<(Report, Instant)>,
}
impl ResultPresentation {
    const MIN_RUNNING: Duration = Duration::from_millis(300);
    // A missing frame callback must not leave a completed command on screen.
    const FRAME_TIMEOUT: Duration = Duration::from_secs(1);

    fn running(&mut self, presented: Instant) {
        self.running_since = Some(presented);
        if let Some((_, until)) = &mut self.pending {
            *until = presented + Self::MIN_RUNNING;
        }
    }

    fn finish(&mut self, report: Report, now: Instant) -> bool {
        // Short commands may exit between two /proc samples.
        let show_running = report.reason != Some(Reason::AuthenticationRejected)
            && matches!(
                report.result,
                keyveil_core::Outcome::Success | keyveil_core::Outcome::Failed
            );
        let until = if show_running {
            self.running_since
                .map_or(now + Self::FRAME_TIMEOUT, |at| at + Self::MIN_RUNNING)
        } else {
            now
        };
        self.pending = Some((report, until));
        show_running && self.running_since.is_none()
    }

    fn ready(&mut self, now: Instant) -> Option<Report> {
        let (_, until) = self.pending?;
        if now < until {
            return None;
        }
        self.pending.take().map(|(report, _)| report)
    }
}

pub fn show(
    id: String,
    mut state: OverlayState,
    output: keyveil_core::Overlay,
    mut request: Request,
) -> Report {
    let Ok(dir) = keyveil_daemon::runtime_dir() else {
        return Report::interrupted(Reason::Unavailable, true);
    };
    let socket = dir.join("daemon.sock");
    let Ok(mut client) = Client::connect(&socket) else {
        return Report::interrupted(Reason::Unavailable, true);
    };
    let kind = match &request {
        Request::Notification(_, kind) => *kind,
        Request::Sudo(_) => Kind::AgentSudo,
    };
    let deadline_ms = now_ms() + 120_000;
    let mut confirmed_before_grant = false;
    let mut cmd = Command::Request {
        id: id.clone(),
        kind,
        deadline_ms,
    };
    loop {
        if matches!(&request, Request::Sudo(exec) if exec.withdrawn()) {
            return Report::interrupted(Reason::User, true);
        }
        if now_ms() >= deadline_ms {
            return Report::interrupted(Reason::Deadline, true);
        }
        if let Request::Notification(rx, _) = &request
            && let Ok(event) = rx.try_recv()
        {
            if !matches!(
                event,
                keyveil_overlay::Event::TouchConfirmed | keyveil_overlay::Event::WaitingFinished
            ) {
                return Report::interrupted(Reason::User, true);
            }
            confirmed_before_grant = true;
            state.event(event);
        }
        match client.send(&cmd) {
            Ok(Event::Granted { id: owner }) if owner == id => break,
            Ok(Event::Queued) => {
                // Do not replay an already completed notification behind another request.
                if confirmed_before_grant {
                    return Report::interrupted(Reason::User, true);
                }
                thread::sleep(Duration::from_millis(50));
                cmd = Command::Poll
            }
            Ok(Event::Rejected) => return Report::interrupted(Reason::Rejected, true),
            _ => return Report::interrupted(Reason::LeaseLost, true),
        }
    }
    let lease = lease::Lease::start(client, id.clone(), deadline_ms);
    if let Request::Sudo(exec) = &mut request
        && exec.bind(&id, deadline_ms).is_err()
    {
        lease.finish(true);
        return Report::interrupted(Reason::Unavailable, true);
    }
    let status = status::Subscription::start(socket);
    let lease_id = id.clone();
    let (done, finished) = mpsc::channel();
    let (shutdown, disconnected) = mpsc::channel::<()>();
    let result = ui::launch(state, output, move |handle, app| {
        thread::spawn(move || {
            let started = Instant::now();
            let mut confirmed_at = confirmed_before_grant.then_some(started);
            let (feedback, presented) = mpsc::channel();
            let mut waiting_since = started;
            let mut observed = 0;
            let mut requested = false;
            let mut completed = None;
            let mut result_presentation = ResultPresentation::default();
            let (frame, running_frame) = mpsc::channel();
            let mut frame = Some(frame);
            let mut show_running = || {
                if let Some(frame) = frame.take() {
                    handle.update(move |s, tx| {
                        if !s.closed {
                            s.scene = Scene::Running;
                            s.collapsed = true;
                            tx.after_presented(move |_: &mut OverlayState, outcome, _| {
                                if matches!(outcome, ui::PresentedOutcome::Presented(_)) {
                                    let _ = frame.send(Instant::now());
                                }
                            });
                        }
                    });
                }
            };
            let mut progress = None;
            let mut pending_snapshot = None;
            let check_lease = || {
                if lease.check()? {
                    ui::focus(&handle);
                }
                Ok(())
            };
            let reason = loop {
                if disconnected
                    .try_recv()
                    .is_err_and(|e| e == mpsc::TryRecvError::Disconnected)
                {
                    break Reason::UiDisconnected;
                }
                if matches!(&request, Request::Sudo(exec) if exec.withdrawn()) {
                    break Reason::User;
                }
                if now_ms() >= deadline_ms {
                    break Reason::Deadline;
                }
                if let Err(reason) = check_lease() {
                    break reason;
                }
                if let Request::Notification(rx, _) = &request {
                    if let Ok(event) = rx.try_recv() {
                        if matches!(
                            event,
                            keyveil_overlay::Event::TouchConfirmed
                                | keyveil_overlay::Event::WaitingFinished
                        ) {
                            confirmed_at = Some(Instant::now());
                        }
                        handle.update(move |s, _| s.event(event));
                    }
                    if confirmed_at.is_some_and(|t| t.elapsed() >= Duration::from_millis(800)) {
                        confirmed_at = None;
                        handle.update(|s, _| s.event(keyveil_overlay::Event::Close));
                    }
                }
                if let Some(update) = status.take() {
                    handle.update(move |state, _| status::apply(state, update));
                }
                // The UI thread orders this snapshot with Esc, close and collapse.
                let launched = matches!(&request, Request::Sudo(exec) if exec.launched());
                // Reaping the child must not put its pending result back under
                // the prompt's startup timeout.
                let past_startup = launched || completed.is_some();
                let snapshot =
                    match snapshot::poll(&mut pending_snapshot, started, past_startup, |tx| {
                        handle.update_if(move |s, _| {
                            let _ = tx.send(Snapshot {
                                closed: s.closed,
                                finished: ui::finished(s),
                                held: s.held(),
                                generation: s.presentation_generation(),
                                permit: s.launch_permit(),
                                visible: ui::command_visible(s),
                            });
                            false
                        });
                    }) {
                        Ok(None) if !launched => continue,
                        Ok(snapshot) => snapshot,
                        Err(reason) => break reason,
                    };
                if let Some(s) = &snapshot
                    && dismiss(&mut request, &mut completed, s.closed, s.finished)
                {
                    break Reason::User;
                }
                if let Ok(at) = running_frame.try_recv() {
                    result_presentation.running(at);
                }
                if let Request::Sudo(exec) = &mut request
                    && completed.is_none()
                {
                    if let Some(s) = &snapshot
                        && !launched
                        && (s.held || s.generation != observed)
                    {
                        exec.hold(started.elapsed().as_millis() as u64);
                        observed = s.generation;
                        requested = false;
                        waiting_since = Instant::now();
                    }
                    if exec.needs_presentation() {
                        let Some(Snapshot {
                            held,
                            visible,
                            generation,
                            ..
                        }) = snapshot
                        else {
                            continue;
                        };
                        if !held && waiting_since.elapsed() > Duration::from_secs(5) {
                            break Reason::UiTimeout;
                        }
                        if !requested
                            && visible
                            && waiting_since.elapsed() >= Duration::from_millis(500)
                        {
                            requested = true;
                            let reply = feedback.clone();
                            handle.after_presented(move |s, outcome, _| {
                                if s.presentation_generation() == generation {
                                    let valid = ui::command_visible(s)
                                        && matches!(
                                            outcome,
                                            ui::PresentedOutcome::Presented(Some(_))
                                        );
                                    let _ = reply.send((generation, valid.then(Instant::now)));
                                }
                            });
                        }
                        if let Ok((epoch, timestamp)) = presented.try_recv()
                            && epoch == generation
                            && !held
                        {
                            let Some(time) = timestamp else {
                                break Reason::Unavailable;
                            };
                            if let Err(reason) = exec.presented(time, started) {
                                break reason;
                            }
                            // Recheck lease and presentation generation before attempting launch.
                            continue;
                        }
                    } else {
                        if now_ms() >= deadline_ms {
                            break Reason::Deadline;
                        }
                        let result = match &snapshot {
                            Some(s) => exec.poll(
                                &id,
                                started.elapsed().as_millis() as u64,
                                !s.held,
                                &s.permit,
                                check_lease,
                            ),
                            // No new launch is possible without a fresh UI reply.
                            None => exec.poll_child(),
                        };
                        match result {
                            Err(Reason::User) => {
                                completed = Some(exec.stop(Reason::User));
                                handle.update(|s, _| s.event(keyveil_overlay::Event::Close));
                            }
                            Err(reason) => break reason,
                            Ok(Some(report)) => {
                                completed = Some(report);
                                if result_presentation.finish(report, Instant::now()) {
                                    show_running();
                                }
                            }
                            Ok(None) if exec.running() => show_running(),
                            Ok(None) => {
                                let seconds = exec.countdown();
                                if progress != Some(seconds) {
                                    progress = Some(seconds);
                                    handle.update_if(move |s, _| {
                                        let scene = if seconds.is_some() {
                                            Scene::Countdown
                                        } else {
                                            Scene::Agent
                                        };
                                        let changed = s.scene != scene
                                            || seconds.is_some_and(|n| s.countdown != n);
                                        s.scene = scene;
                                        if let Some(n) = seconds {
                                            s.countdown = n
                                        }
                                        changed
                                    });
                                }
                            }
                        }
                    }
                }
                if snapshot.as_ref().is_some_and(|s| !s.closed)
                    && let Some(report) = result_presentation.ready(Instant::now())
                {
                    handle.update(move |s, _| {
                        if !s.closed {
                            report.display(s);
                        }
                    });
                }
                thread::sleep(Duration::from_millis(35));
            };
            let report = completed.unwrap_or_else(|| match &mut request {
                Request::Notification(..) => Report::interrupted(reason, true),
                Request::Sudo(exec) => exec.stop(reason),
            });
            handle.close();
            app.quit();
            let _ = done.send((report, lease));
        });
    });
    drop(shutdown);
    if kind == Kind::AgentSudo {
        let _ = std::fs::remove_file(dir.join(format!("{lease_id}.permit")));
    }
    if let Ok((report, lease)) = finished.recv() {
        lease.finish(report.stopped);
        report
    } else {
        Report::interrupted(Reason::Unavailable, result.is_err())
    }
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

#[cfg(test)]
mod dismissal_tests {
    use super::*;

    #[test]
    fn cancelling_stops_the_request_before_waiting_for_the_exit_animation() {
        let invocation = Invocation::parse(
            &["--impact", "test", "--", "/bin/true"].map(String::from),
            "/tmp".into(),
        )
        .unwrap();
        let mut request = Request::Sudo(Box::new(Execution::new(invocation, false)));
        let mut completed = None;
        let mut state = OverlayState::new(Scene::Agent);
        let permit = state.launch_permit();
        state.tick(1.);
        assert!(!dismiss(&mut request, &mut completed, false, false));
        assert!(completed.is_none());
        state.event(keyveil_overlay::Event::Close);
        assert!(!permit.commit());
        assert!(!dismiss(
            &mut request,
            &mut completed,
            state.closed,
            ui::finished(&state)
        ));
        let report = completed.unwrap();
        assert_eq!(report.result, keyveil_core::Outcome::Cancelled);
        assert!(report.stopped);
        assert_eq!(state.scene, Scene::Agent);
        assert!(dismiss(&mut request, &mut completed, true, true));
        assert_eq!(completed.unwrap().result, report.result);
    }

    #[test]
    fn closing_a_completed_request_keeps_its_result_while_animating() {
        let (_, rx) = mpsc::channel();
        let mut request = Request::Notification(rx, Kind::Notification);
        let mut completed = Some(Report {
            result: keyveil_core::Outcome::Success,
            code: Some(0),
            reason: None,
            stopped: true,
        });
        assert!(!dismiss(&mut request, &mut completed, true, false));
        assert_eq!(completed.unwrap().code, Some(0));
        assert!(dismiss(&mut request, &mut completed, true, true));
        assert_eq!(completed.unwrap().result, keyveil_core::Outcome::Success);
    }

    #[test]
    fn successful_sudo_keeps_the_display_until_the_completion_animation_finishes() {
        let invocation = Invocation::parse(
            &["--impact", "test", "--", "/bin/true"].map(String::from),
            "/tmp".into(),
        )
        .unwrap();
        let mut request = Request::Sudo(Box::new(Execution::plugin(invocation)));
        let report = Report {
            result: keyveil_core::Outcome::Success,
            code: Some(0),
            reason: None,
            stopped: true,
        };
        let mut completed = Some(report);
        let mut state = OverlayState::new(Scene::Running);
        state.theme.animation = true;
        state.tick(10.);
        report.display(&mut state);

        for now in [20., 20.5, 21.27, 21.49] {
            state.tick(now);
            assert!(!ui::finished(&state));
            assert!(!dismiss(
                &mut request,
                &mut completed,
                state.closed,
                ui::finished(&state)
            ));
            assert_eq!(completed.unwrap().result, keyveil_core::Outcome::Success);
        }
        state.tick(21.5);
        assert!(state.closed);
        assert!(ui::finished(&state));
        assert!(dismiss(
            &mut request,
            &mut completed,
            state.closed,
            ui::finished(&state)
        ));
        let completed = completed.unwrap();
        assert_eq!(completed.result, keyveil_core::Outcome::Success);
        assert_eq!(completed.code, Some(0));
        assert_eq!(completed.reason, None);
        assert!(completed.stopped);
    }
}

#[cfg(test)]
mod result_presentation_tests {
    use super::*;
    use keyveil_core::Outcome;

    fn report(result: Outcome) -> Report {
        Report {
            result,
            code: Some(if result == Outcome::Success { 0 } else { 1 }),
            reason: None,
            stopped: true,
        }
    }
    #[test]
    fn short_commands_get_a_running_phase_timed_from_the_first_frame() {
        for outcome in [Outcome::Success, Outcome::Failed] {
            let mut presentation = ResultPresentation::default();
            let now = Instant::now();
            assert!(presentation.finish(report(outcome), now));
            let frame = now + Duration::from_millis(400);
            assert!(presentation.ready(frame).is_none());
            presentation.running(frame);
            assert!(
                presentation
                    .ready(frame + Duration::from_millis(299))
                    .is_none()
            );
            assert_eq!(
                presentation
                    .ready(frame + Duration::from_millis(300))
                    .unwrap()
                    .result,
                outcome
            );
            assert!(presentation.ready(frame + Duration::from_secs(1)).is_none());
        }
    }

    #[test]
    fn missing_frame_feedback_does_not_block_the_result() {
        let mut presentation = ResultPresentation::default();
        let now = Instant::now();
        assert!(presentation.finish(report(Outcome::Success), now));
        assert!(presentation.ready(now + Duration::from_secs(1)).is_some());
    }

    #[test]
    fn observed_running_does_not_delay_an_already_visible_phase() {
        let now = Instant::now();
        let mut presentation = ResultPresentation::default();
        presentation.running(now);
        assert!(!presentation.finish(report(Outcome::Failed), now + Duration::from_secs(1)));
        assert!(presentation.ready(now + Duration::from_secs(1)).is_some());
    }
    #[test]
    fn authentication_rejection_does_not_claim_execution_started() {
        let now = Instant::now();
        let mut presentation = ResultPresentation::default();
        let mut rejection = report(Outcome::Failed);
        rejection.reason = Some(Reason::AuthenticationRejected);
        assert!(!presentation.finish(rejection, now));
        assert!(presentation.ready(now).is_some());
    }
}
