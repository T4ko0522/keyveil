//! Issue #78: observe completion while a post-authentication UI reply is late.
use super::{
    lease::{check, grant},
    snapshot,
};
use crate::execution::tests::launched;
use crate::request::{Effect, Event as RequestEvent, SudoEnd, UiEffect, UiEvent, tests::committed};
use keyveil_core::Outcome;
use keyveil_daemon::lease::{End, LeaseSession};
use keyveil_daemon::{Client, Command, Event};
use keyveil_history::Reason;
use keyveil_overlay::{OverlayState, Scene};
use std::{
    io::{BufReader, Write},
    os::unix::net::UnixListener,
    thread,
    time::{Duration, Instant},
};

pub(super) fn monitored_lease(
    root: &std::path::Path,
) -> (LeaseSession, thread::JoinHandle<(usize, bool)>) {
    let socket = root.join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let client = Client::connect(&socket).unwrap();
    let (peer, _) = listener.accept().unwrap();
    // This reproduces the daemon's original limit between requests. Startup
    // and a late UI reply must not stop the independent lease worker polling.
    peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    peer.set_write_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let mut peer = BufReader::new(peer);
    let lease = grant(client, &mut peer, "request");
    let daemon = thread::spawn(move || {
        let mut polls = 0;
        loop {
            let bytes = match keyveil_daemon::read_frame(&mut peer) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => {
                    return (polls, false);
                }
                Err(error) => panic!("daemon connection failed: {error}"),
            };
            let event = match serde_json::from_slice::<Command>(&bytes).unwrap() {
                Command::Poll => {
                    polls += 1;
                    Event::Granted {
                        id: "request".into(),
                    }
                }
                Command::Release { id } if id == "request" => {
                    writeln!(
                        peer.get_mut(),
                        "{}",
                        serde_json::to_string(&Event::Idle).unwrap()
                    )
                    .unwrap();
                    return (polls, true);
                }
                command => panic!("unexpected daemon request: {command:?}"),
            };
            writeln!(peer.get_mut(), "{}", serde_json::to_string(&event).unwrap()).unwrap();
        }
    });
    (lease, daemon)
}

#[test]
fn late_ui_after_authentication_keeps_short_plugin_results_and_the_lease() {
    for (code, expected, scene) in [
        (0_i32, Outcome::Success, Scene::Success),
        (7, Outcome::Failed, Scene::Error),
    ] {
        let root = tempfile::tempdir().unwrap();
        let (mut lease, daemon) = monitored_lease(root.path());
        let (mut execution, mut session) = launched(root.path(), true);
        // Authentication already outlived the five-second startup UI deadline.
        let started = Instant::now() - Duration::from_millis(5200);
        let mut pending = None;
        let mut reply = None;
        let mut coordinator = committed(started);
        check(&mut lease, 1).unwrap();
        assert!(
            snapshot::poll(&mut pending, started, execution.launched(), |tx| {
                // Queue the exit at the session boundary while withholding the UI
                // reply. Channels, rather than scheduler timing, order the events.
                reply = Some(tx);
                session.write_all(&(code << 8).to_ne_bytes()).unwrap();
            })
            .unwrap()
            .is_none()
        );
        let completed = execution.poll_child().unwrap();
        let report = completed.expect("exit precedes UI reply");
        assert!(!execution.launched());
        assert!(pending.is_some());
        assert_eq!(report.result, expected);
        assert_eq!(report.code, Some(code));
        assert_eq!(report.status(), code as u8);
        assert_eq!(report.reason, None);
        assert!(report.stopped);
        let finished_at = Instant::now();
        assert_eq!(
            coordinator.step(finished_at, RequestEvent::Settled(report)),
            [Effect::Ui(UiEffect::ShowRunning)]
        );
        // Reaping the child must not reapply the startup deadline while the
        // same UI callback is still pending.
        check(&mut lease, 2).unwrap();
        assert!(
            snapshot::poll(&mut pending, started, completed.is_some(), |_| {
                panic!("replaced the outstanding UI callback")
            })
            .unwrap()
            .is_none()
        );
        let mut state = OverlayState::new(Scene::Running);
        reply
            .unwrap()
            .send((state.closed, keyveil_overlay::ui::finished(&state)))
            .unwrap();
        let snapshot = snapshot::poll(&mut pending, started, true, |_| {
            panic!("replaced the outstanding UI callback")
        })
        .unwrap()
        .unwrap();
        assert_eq!(snapshot, (false, false));
        coordinator.step(
            finished_at,
            RequestEvent::Ui(UiEvent::RunningPresented(finished_at)),
        );
        let displayed_at = finished_at + Duration::from_millis(300);
        let effects = coordinator.step(displayed_at, RequestEvent::Tick);
        let [Effect::Ui(UiEffect::ShowResult(view))] = effects.as_slice() else {
            panic!("the result must follow the running frame")
        };
        view.display(&mut state);
        assert_eq!(state.scene, scene);
        assert!(!state.closed);
        coordinator.step(displayed_at, RequestEvent::Ui(UiEvent::Dismissed));
        assert_eq!(
            coordinator.step(displayed_at, RequestEvent::Ui(UiEvent::Exited)),
            [Effect::EndLease(SudoEnd::Release)]
        );
        let end = lease.end(End::Release);
        coordinator.step(displayed_at, RequestEvent::LeaseEnded(end));
        assert_eq!(coordinator.result().unwrap().code, Some(code));
        let (polls, released) = daemon.join().unwrap();
        assert!(polls > 0 && released);
    }
}

#[test]
fn cancelling_during_a_late_ui_reply_revokes_the_plugin_without_an_exit_code() {
    use std::io::Read;
    let root = tempfile::tempdir().unwrap();
    let (mut lease, daemon) = monitored_lease(root.path());
    let (mut execution, mut session) = launched(root.path(), true);
    let mut pending = None;
    let mut reply = None;
    let started = Instant::now() - Duration::from_millis(5200);
    assert!(
        snapshot::poll(&mut pending, started, true, |tx| reply = Some(tx),)
            .unwrap()
            .is_none()
    );
    check(&mut lease, 1).unwrap();
    let mut request = committed(started);
    reply.unwrap().send(UiEvent::CancelRequested).unwrap();
    let snapshot = snapshot::poll(&mut pending, started, true, |_| {
        panic!("replaced the outstanding UI callback")
    })
    .unwrap()
    .unwrap();
    let now = Instant::now();
    assert_eq!(
        request.step(now, RequestEvent::Ui(snapshot)),
        [Effect::Interrupt(Reason::User)]
    );
    let report = execution.stop(Reason::User);
    assert!(request.step(now, RequestEvent::Settled(report)).is_empty());
    assert_eq!(report.result, Outcome::Unknown);
    assert_eq!(report.reason, Some(Reason::User));
    assert_eq!(report.code, None);
    assert!(!root.path().join("request.permit").exists());
    session
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    assert_eq!(session.read(&mut [0]).unwrap(), 0);
    assert_eq!(
        request.step(now, RequestEvent::Ui(UiEvent::Dismissed)),
        [Effect::Ui(UiEffect::Close)]
    );
    assert_eq!(
        request.step(now, RequestEvent::Ui(UiEvent::Exited)),
        [Effect::EndLease(SudoEnd::Disconnect)]
    );
    let end = lease.end(End::Disconnect);
    request.step(now, RequestEvent::LeaseEnded(end));
    assert_eq!(request.result().unwrap().reason, Some(Reason::User));
    // This fixture confirms only the local session, so plugins retain an
    // unknown result; release is sent only after confirmed full cleanup.
    let (polls, released) = daemon.join().unwrap();
    assert!(polls > 0 && !released);
}
