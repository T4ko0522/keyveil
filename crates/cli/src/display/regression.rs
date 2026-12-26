//! Issue #78: observe completion while a post-authentication UI reply is late.
use super::{Request, ResultPresentation, Snapshot, dismiss, lease::Lease, snapshot};
use crate::{execution::tests::launched, now_ms};
use keyveil_core::Outcome;
use keyveil_daemon::{Client, Command, Event};
use keyveil_history::Reason;
use keyveil_overlay::{OverlayState, Scene};
use std::{
    io::{BufReader, Write},
    os::unix::net::UnixListener,
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};

fn monitored_lease(root: &std::path::Path) -> (Lease, thread::JoinHandle<usize>) {
    let socket = root.join("daemon.sock");
    let listener = UnixListener::bind(&socket).unwrap();
    let client = Client::connect(&socket).unwrap();
    let (peer, _) = listener.accept().unwrap();
    // This reproduces the daemon's original limit between requests. Startup
    // and a late UI reply must not stop the independent lease worker polling.
    peer.set_read_timeout(Some(Duration::from_secs(1))).unwrap();
    peer.set_write_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let daemon = thread::spawn(move || {
        let mut peer = BufReader::new(peer);
        let mut polls = 0;
        loop {
            let bytes = match keyveil_daemon::read_frame(&mut peer) {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof => return polls,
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
                    return polls;
                }
                command => panic!("unexpected daemon request: {command:?}"),
            };
            writeln!(peer.get_mut(), "{}", serde_json::to_string(&event).unwrap()).unwrap();
        }
    });
    (
        Lease::start(client, "request".into(), now_ms() + 10_000),
        daemon,
    )
}

fn response(state: &mut OverlayState, closed: bool, finished: bool) -> Snapshot {
    Snapshot {
        closed,
        finished,
        held: false,
        generation: state.presentation_generation(),
        permit: state.launch_permit(),
        visible: true,
    }
}

#[test]
fn late_ui_after_authentication_keeps_short_plugin_results_and_the_lease() {
    for (code, expected, scene) in [
        (0_i32, Outcome::Success, Scene::Success),
        (7, Outcome::Failed, Scene::Error),
    ] {
        let root = tempfile::tempdir().unwrap();
        let (lease, daemon) = monitored_lease(root.path());
        let (mut execution, mut session) = launched(root.path(), true);
        // Authentication already outlived the five-second startup UI deadline.
        let started = Instant::now() - Duration::from_millis(5200);
        let mut pending = None;
        let mut reply = None;
        lease.check().unwrap();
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
        assert!(matches!(
            pending.as_ref().unwrap().try_recv(),
            Err(mpsc::TryRecvError::Empty)
        ));
        assert_eq!(report.result, expected);
        assert_eq!(report.code, Some(code));
        assert_eq!(report.status(), code as u8);
        assert_eq!(report.reason, None);
        assert!(report.stopped);
        let mut presentation = ResultPresentation::default();
        let finished_at = Instant::now();
        assert!(presentation.finish(report, finished_at));
        assert!(presentation.ready(finished_at).is_none());
        // Reaping the child must not reapply the startup deadline while the
        // same UI callback is still pending.
        lease.check().unwrap();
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
            .send(response(&mut state, false, false))
            .unwrap();
        let snapshot = snapshot::poll(&mut pending, started, true, |_| {
            panic!("replaced the outstanding UI callback")
        })
        .unwrap()
        .unwrap();
        assert!(!snapshot.closed);
        assert!(!snapshot.finished);
        presentation.running(finished_at);
        presentation
            .ready(finished_at + ResultPresentation::MIN_RUNNING)
            .expect("the result becomes displayable after the running frame")
            .display(&mut state);
        assert_eq!(state.scene, scene);
        assert!(!state.closed);
        lease.finish(true);
        assert!(daemon.join().unwrap() > 0);
    }
}

#[test]
fn cancelling_during_a_late_ui_reply_revokes_the_plugin_without_an_exit_code() {
    use std::io::Read;
    let root = tempfile::tempdir().unwrap();
    let (lease, daemon) = monitored_lease(root.path());
    let (execution, mut session) = launched(root.path(), true);
    let mut request = Request::Sudo(Box::new(execution));
    let mut pending = None;
    let mut reply = None;
    let started = Instant::now() - Duration::from_millis(5200);
    assert!(
        snapshot::poll(&mut pending, started, true, |tx| reply = Some(tx),)
            .unwrap()
            .is_none()
    );
    lease.check().unwrap();
    let mut state = OverlayState::new(Scene::Running);
    reply
        .unwrap()
        .send(response(&mut state, true, false))
        .unwrap();
    let snapshot = snapshot::poll(&mut pending, started, true, |_| {
        panic!("replaced the outstanding UI callback")
    })
    .unwrap()
    .unwrap();
    let mut completed = None;
    assert!(!dismiss(
        &mut request,
        &mut completed,
        snapshot.closed,
        snapshot.finished
    ));
    let report = completed.expect("closing cancels before the exit animation finishes");
    assert_eq!(report.result, Outcome::Unknown);
    assert_eq!(report.reason, Some(Reason::User));
    assert_eq!(report.code, None);
    assert!(!root.path().join("request.permit").exists());
    session
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    assert_eq!(session.read(&mut [0]).unwrap(), 0);
    assert!(dismiss(&mut request, &mut completed, true, true));
    assert_eq!(completed.unwrap().reason, Some(Reason::User));
    lease.finish(report.stopped);
    // This fixture confirms only the local session, so plugins retain an
    // unknown result; release is sent only after confirmed full cleanup.
    assert!(daemon.join().unwrap() > 0);
}
