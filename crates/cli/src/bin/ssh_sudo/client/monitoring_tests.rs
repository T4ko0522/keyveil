use super::*;
use keyveil_cli::request::PanelEvent;
use keyveil_daemon::{Command, Event};
use std::{
    io::{BufRead, BufReader},
    os::unix::net::{UnixListener, UnixStream},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};

// These limits only detect a hung fixture. Test progression uses messages, not
// relative sleeps; the deadline tests retain a real, fixed request deadline.
const FIXTURE_TIMEOUT: Duration = Duration::from_secs(10);

struct SnapshotRequest {
    reply: mpsc::Sender<Snapshot>,
    presented: mpsc::Sender<Frame>,
    pending: Arc<AtomicBool>,
}

impl SnapshotRequest {
    fn respond(self, closed: bool) {
        self.respond_after_frame(closed, true);
    }

    fn present(&self) {
        let generation = OverlayState::new(Scene::Confirm).presentation_generation();
        self.presented.send((generation, Instant::now())).unwrap();
    }

    fn respond_after_frame(self, closed: bool, present: bool) {
        self.respond_generation(closed, present, false);
    }

    fn respond_generation(self, closed: bool, present: bool, advance: bool) {
        let mut state = OverlayState::new(Scene::Confirm);
        if advance {
            state.event(keyveil_overlay::Event::ToggleCollapse);
            state.event(keyveil_overlay::Event::ToggleCollapse);
        }
        let generation = state.presentation_generation();
        self.pending.store(false, Ordering::SeqCst);
        if present {
            self.present();
        }
        self.reply
            .send((closed, false, generation, Some(state.launch_permit())))
            .unwrap();
    }

    fn disconnect(self) {
        self.pending.store(false, Ordering::SeqCst);
    }
}

enum Notice {
    Snapshot(SnapshotRequest),
    Running,
    Approved,
    RemoteDisconnected,
    Poll,
    Close,
    LeaseDisconnected,
    Done(ResultCode),
}

struct TestUi {
    notices: mpsc::Sender<Notice>,
    pending: Arc<AtomicBool>,
}

impl MonitorUi for TestUi {
    fn snapshot(
        &self,
        reply: mpsc::Sender<Snapshot>,
        presented: mpsc::Sender<Frame>,
        _: Option<u64>,
    ) {
        assert!(
            !self.pending.swap(true, Ordering::SeqCst),
            "duplicate pending UI request"
        );
        assert!(
            self.notices
                .send(Notice::Snapshot(SnapshotRequest {
                    reply,
                    presented,
                    pending: self.pending.clone()
                }))
                .is_ok()
        );
    }
    fn focus(&self) {}
    fn running(&self) {
        assert!(self.notices.send(Notice::Running).is_ok());
    }
}

#[derive(Clone, Copy)]
enum Case {
    FrameBeforeSnapshot,
    StaleFrameBeforeSnapshot,
    ApprovalBeforeFrame,
    Complete {
        snapshots: usize,
        delay_first_frame: bool,
    },
    Revoke,
    Disconnect,
    RendererExit,
    ExitBeforeApproval,
    CloseUi,
    DisconnectUi,
    DeadlineBeforeApproval,
    DeadlineBeforeReady,
}

#[derive(Default)]
struct Stats {
    snapshots: usize,
    polls_before_first_frame: usize,
    pending_on_close: bool,
    approvals: usize,
}

fn run_fixture(case: Case, ssh_startup: Duration) -> (ResultCode, Vec<Command>, Stats) {
    let root = tempfile::tempdir().unwrap();
    let marker = root.path().join("remote-finished");
    let control_listener = UnixListener::bind(root.path().join("remote.sock")).unwrap();
    let link = connection_mode(
        ssh_startup,
        "controlled",
        Some(&marker),
        Some(&root.path().join("remote.sock")),
    );
    let (mut control, _) = control_listener.accept().unwrap();
    control.set_read_timeout(Some(FIXTURE_TIMEOUT)).unwrap();
    let (notices, incoming) = mpsc::channel();
    let remote_notices = notices.clone();
    let mut remote_control = BufReader::new(control.try_clone().unwrap());
    let remote = thread::spawn(move || {
        let mut line = String::new();
        if remote_control.read_line(&mut line).unwrap() != 0 {
            assert_eq!(line, "approved\n");
            assert!(remote_notices.send(Notice::Approved).is_ok());
        } else {
            assert!(remote_notices.send(Notice::RemoteDisconnected).is_ok());
        }
    });
    let listener = UnixListener::bind(root.path().join("daemon.sock")).unwrap();
    let exited = Arc::new(AtomicBool::new(false));
    let action = Arc::new(AtomicU8::new(0));
    let events = Arc::new(Mutex::new(Vec::new()));
    let service_events = events.clone();
    let service_exited = exited.clone();
    let service_action = action.clone();
    let service_notices = notices.clone();
    let service = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream.set_read_timeout(Some(FIXTURE_TIMEOUT)).unwrap();
        let mut reader = BufReader::new(stream.try_clone().unwrap());
        while let Ok(frame) = keyveil_daemon::read_frame(&mut reader) {
            let cmd: Command = serde_json::from_slice(&frame).unwrap();
            let reply = match &cmd {
                Command::Request {
                    id,
                    kind: Kind::SshSudo,
                    ..
                } if id == "lease" => Event::Granted { id: id.clone() },
                Command::Poll => match service_action.load(Ordering::SeqCst) {
                    1 => Event::Revoked { id: "lease".into() },
                    2 => break,
                    _ => Event::Granted { id: "lease".into() },
                },
                Command::Release { id } if id == "lease" => {
                    assert!(
                        service_exited.load(Ordering::SeqCst),
                        "Release preceded UI loop return"
                    );
                    assert!(marker.exists(), "Release preceded SSH cleanup");
                    Event::Idle
                }
                _ => panic!("unexpected command: {cmd:?}"),
            };
            let poll = matches!(cmd, Command::Poll);
            service_events.lock().unwrap().push(cmd);
            serde_json::to_writer(&mut stream, &reply).unwrap();
            stream.write_all(b"\n").unwrap();
            if poll {
                assert!(service_notices.send(Notice::Poll).is_ok());
            }
        }
        let _ = service_notices.send(Notice::LeaseDisconnected);
    });
    let client = Client::connect(&root.path().join("daemon.sock")).unwrap();
    let budget = if matches!(
        case,
        Case::DeadlineBeforeApproval | Case::DeadlineBeforeReady
    ) {
        Duration::from_millis(200)
    } else {
        TIMEOUT
    };
    // Like run(), the request budget starts after the SSH challenge completes.
    let deadline = Instant::now() + budget;
    let lease = LeaseSession::start(
        client,
        Spec::new("lease".into(), Kind::SshSudo, deadline, TICK, TICK).unwrap(),
    )
    .unwrap();
    let (open, requested) = mpsc::channel();
    let (ui, panels) = mpsc::channel();
    let owner_notices = notices.clone();
    let owner = thread::spawn(move || {
        let result = runtime::monitor(lease, link, &request(), deadline, open, panels);
        assert!(owner_notices.send(Notice::Done(result)).is_ok());
    });
    requested.recv_timeout(FIXTURE_TIMEOUT).unwrap();
    let pending = Arc::new(AtomicBool::new(false));
    let ready = || {
        let close_notices = notices.clone();
        assert!(
            ui.send(PanelEvent::Ready {
                panel: TestUi {
                    notices: notices.clone(),
                    pending: pending.clone()
                },
                close: Box::new(move || {
                    assert!(close_notices.send(Notice::Close).is_ok());
                }),
            })
            .is_ok()
        );
    };
    if !matches!(case, Case::DeadlineBeforeReady) {
        ready();
    }
    let mut exit_sent = false;
    if matches!(case, Case::ExitBeforeApproval) {
        exited.store(true, Ordering::SeqCst);
        assert!(ui.send(PanelEvent::Exited).is_ok());
        exit_sent = true;
    }
    let mut stats = Stats::default();
    let mut polls = 0;
    let mut approved = false;
    let mut released = false;
    let mut gate_poll = None;
    let mut close_poll = None;
    let mut delayed_first = None;
    let mut frame_before_snapshot = None;
    let mut late_frame = None;
    // Owning an unanswered request is the stopped renderer. It cannot reply
    // accidentally when the scheduler takes longer than a chosen sleep.
    let mut held = Vec::new();
    let result = loop {
        match incoming
            .recv_timeout(FIXTURE_TIMEOUT)
            .expect("fixture stopped progressing")
        {
            Notice::Snapshot(snapshot) => {
                stats.snapshots += 1;
                if stats.snapshots == 1 {
                    if matches!(
                        case,
                        Case::FrameBeforeSnapshot | Case::StaleFrameBeforeSnapshot
                    ) {
                        snapshot.present();
                        frame_before_snapshot = Some((snapshot, polls));
                    } else if matches!(case, Case::ApprovalBeforeFrame) {
                        late_frame = Some(snapshot.presented.clone());
                        snapshot.respond_after_frame(false, false);
                    } else if matches!(
                        case,
                        Case::ExitBeforeApproval
                            | Case::DeadlineBeforeApproval
                            | Case::DeadlineBeforeReady
                    ) {
                        held.push(snapshot);
                    } else if matches!(
                        case,
                        Case::Complete {
                            delay_first_frame: true,
                            ..
                        }
                    ) && polls < 3
                    {
                        delayed_first = Some(snapshot);
                    } else {
                        stats.polls_before_first_frame = polls;
                        snapshot.respond(false);
                    }
                } else {
                    match case {
                        Case::CloseUi => snapshot.respond(true),
                        Case::DisconnectUi => snapshot.disconnect(),
                        Case::Complete { snapshots, .. } if stats.snapshots < snapshots => {
                            snapshot.respond(false)
                        }
                        _ => {
                            gate_poll.get_or_insert(polls);
                            held.push(snapshot);
                        }
                    }
                }
            }
            Notice::Approved => {
                approved = true;
                stats.approvals += 1;
            }
            Notice::Running => (),
            Notice::Poll => {
                polls += 1;
                if frame_before_snapshot
                    .as_ref()
                    .is_some_and(|(_, at)| polls >= at + 3)
                    && let Some((snapshot, _)) = frame_before_snapshot.take()
                {
                    snapshot.respond_generation(
                        false,
                        false,
                        matches!(case, Case::StaleFrameBeforeSnapshot),
                    );
                }
                if polls >= 3
                    && let Some(snapshot) = delayed_first.take()
                {
                    stats.polls_before_first_frame = polls;
                    snapshot.respond(false);
                }
            }
            Notice::Close => {
                if let Some(late) = late_frame.take() {
                    let generation = OverlayState::new(Scene::Confirm).presentation_generation();
                    assert!(late.send((generation, Instant::now())).is_ok());
                }
                stats.pending_on_close = pending.load(Ordering::SeqCst);
                assert!(
                    !events
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|c| matches!(c, Command::Release { .. })),
                    "close request alone released the lease"
                );
                // With an active lease, keep Exited behind another serviced Poll.
                // Revoked, disconnected and expired leases no longer poll.
                if matches!(
                    case,
                    Case::Revoke
                        | Case::Disconnect
                        | Case::DeadlineBeforeApproval
                        | Case::DeadlineBeforeReady
                ) {
                    exited.store(true, Ordering::SeqCst);
                    assert!(ui.send(PanelEvent::Exited).is_ok());
                    exit_sent = true;
                } else {
                    close_poll = Some(polls);
                }
            }
            Notice::RemoteDisconnected => {
                if matches!(case, Case::DeadlineBeforeReady) {
                    ready();
                }
            }
            Notice::LeaseDisconnected => (),
            Notice::Done(result) => break result,
        }
        if !released && approved && gate_poll.is_some_and(|at| polls >= at + 3) {
            released = true;
            match case {
                Case::Complete { .. } | Case::FrameBeforeSnapshot => {
                    control.write_all(b"complete\n").unwrap()
                }
                Case::Revoke => action.store(1, Ordering::SeqCst),
                Case::Disconnect => action.store(2, Ordering::SeqCst),
                Case::RendererExit => {
                    exited.store(true, Ordering::SeqCst);
                    assert!(ui.send(PanelEvent::Exited).is_ok());
                    exit_sent = true;
                }
                _ => (),
            }
        }
        if !exit_sent && close_poll.is_some_and(|at| polls > at) {
            exited.store(true, Ordering::SeqCst);
            assert!(ui.send(PanelEvent::Exited).is_ok());
            exit_sent = true;
        }
    };
    owner.join().unwrap();
    drop(ui);
    service.join().unwrap();
    remote.join().unwrap();
    let commands = std::mem::take(&mut *events.lock().unwrap());
    (result, commands, stats)
}

fn connection_mode(
    startup: Duration,
    mode: &str,
    marker: Option<&std::path::Path>,
    control: Option<&std::path::Path>,
) -> Connection {
    let mut cmd = Process::new(std::env::current_exe().unwrap());
    cmd.args([
        "--exact",
        "client::monitoring_tests::remote_fixture",
        "--ignored",
        "--nocapture",
    ])
    .env(
        "KEYVEIL_TEST_SSH_STARTUP_MS",
        startup.as_millis().to_string(),
    )
    .env("KEYVEIL_TEST_SSH_MODE", mode)
    .stdin(Stdio::piped())
    .stdout(Stdio::piped());
    if let Some(marker) = marker {
        cmd.env("KEYVEIL_TEST_SSH_MARKER", marker);
    }
    if let Some(control) = control {
        cmd.env("KEYVEIL_TEST_SSH_CONTROL", control);
    }
    let child = cmd.spawn().unwrap();
    let output = child.stdout.as_ref().unwrap();
    let until = Instant::now() + FIXTURE_TIMEOUT;
    let mut line = Vec::new();
    loop {
        assert!(Instant::now() < until, "remote fixture did not start");
        assert!(wire::pending(output, until.saturating_duration_since(Instant::now())).unwrap());
        let mut byte = [0];
        assert_ne!(rustix::io::read(output, &mut byte).unwrap(), 0);
        line.push(byte[0]);
        if byte[0] == b'\n' {
            if line == b"REMOTE_READY\n" {
                break;
            }
            line.clear();
        }
    }
    Connection {
        child,
        id: "fixture".into(),
        cache: false,
        sent: false,
    }
}

#[test]
#[ignore = "subprocess fixture for SSH transport tests"]
fn remote_fixture() {
    let startup = std::env::var("KEYVEIL_TEST_SSH_STARTUP_MS").unwrap();
    thread::sleep(Duration::from_millis(startup.parse().unwrap()));
    let mode = std::env::var("KEYVEIL_TEST_SSH_MODE").unwrap();
    let mut control =
        std::env::var_os("KEYVEIL_TEST_SSH_CONTROL").map(|path| UnixStream::connect(path).unwrap());
    println!("REMOTE_READY");
    io::stdout().flush().unwrap();
    let (stop, cancelled) = mpsc::channel();
    let inputs = stop.clone();
    thread::spawn(move || {
        loop {
            let mut line = String::new();
            let eof = io::stdin().read_line(&mut line).unwrap() == 0;
            let cancel = line.trim() == "cancel";
            if inputs.send(line).is_err() || eof || cancel {
                break;
            }
        }
    });
    let completed = if mode == "controlled" {
        let approval = cancelled.recv_timeout(FIXTURE_TIMEOUT).unwrap();
        if request().accepts("fixture", approval.trim()) {
            let peer = control.as_mut().unwrap();
            peer.write_all(b"approved\n").unwrap();
            let mut commands = BufReader::new(peer.try_clone().unwrap());
            thread::spawn(move || {
                let mut line = String::new();
                if commands.read_line(&mut line).unwrap() != 0 {
                    assert_eq!(line, "complete\n");
                    let _ = stop.send("@complete".into());
                }
            });
            match cancelled.recv_timeout(FIXTURE_TIMEOUT).unwrap().trim() {
                "@complete" => true,
                "cancel" | "" => false,
                other => panic!("duplicate approval: {other}"),
            }
        } else {
            assert!(approval.is_empty() || approval.trim() == "cancel");
            false
        }
    } else {
        assert_eq!(cancelled.recv_timeout(FIXTURE_TIMEOUT).unwrap().trim(), "0");
        true
    };
    if completed {
        println!("exit fixture 0");
        if mode == "extra" {
            println!("unexpected");
        }
        io::stdout().flush().unwrap();
        if mode == "controlled" {
            // The client closes stdin after the result. Drain through EOF so a
            // duplicate queued before completion cannot evade the assertion.
            let trailing = cancelled.recv_timeout(FIXTURE_TIMEOUT).unwrap();
            assert!(
                trailing.is_empty(),
                "approval or cancel followed a complete result: {trailing:?}"
            );
        }
    }
    if let Some(marker) = std::env::var_os("KEYVEIL_TEST_SSH_MARKER") {
        std::fs::write(marker, b"finished").unwrap();
    }
    std::process::exit(if mode == "abnormal" { 1 } else { 0 });
}

fn request() -> Request {
    Request::parse(
        &[
            "--login",
            "fixture",
            "--host",
            "fixture.example",
            "--cwd",
            "/",
            "--impact",
            "test",
            "--",
            "/bin/true",
        ]
        .map(String::from),
    )
    .unwrap()
}

fn complete(snapshots: usize) -> Case {
    Case::Complete {
        snapshots,
        delay_first_frame: false,
    }
}

#[test]
fn repeated_ui_approval_is_sent_only_once() {
    let (result, commands, stats) = run_fixture(complete(4), Duration::ZERO);
    assert_eq!(result, ResultCode::Exited(0));
    assert_eq!(stats.snapshots, 4);
    assert_eq!(
        commands
            .iter()
            .filter(|c| matches!(c, Command::Release { .. }))
            .count(),
        1
    );
}

#[test]
fn remote_result_is_received_before_a_stalled_ui_replies() {
    let (result, commands, stats) = run_fixture(complete(2), Duration::ZERO);
    assert_eq!(result, ResultCode::Exited(0));
    assert!(stats.pending_on_close);
    assert!(
        commands
            .iter()
            .filter(|c| matches!(c, Command::Poll))
            .count()
            >= 3
    );
}

#[test]
fn a_frame_received_before_its_snapshot_is_retained_for_approval() {
    let (result, _, stats) = run_fixture(Case::FrameBeforeSnapshot, Duration::ZERO);
    assert_eq!(result, ResultCode::Exited(0));
    assert!(stats.pending_on_close);
}

#[test]
fn an_old_frame_cannot_approve_a_new_visibility_generation() {
    let (result, _, stats) = run_fixture(Case::StaleFrameBeforeSnapshot, Duration::ZERO);
    assert_eq!(result, ResultCode::Denied);
    assert_eq!(stats.approvals, 0);
}

#[test]
fn an_approval_before_presentation_is_not_reused_by_a_late_frame() {
    let (result, _, stats) = run_fixture(Case::ApprovalBeforeFrame, Duration::ZERO);
    assert_eq!(result, ResultCode::Denied);
    assert_eq!(stats.approvals, 0);
}

#[test]
fn delayed_ui_keeps_the_lease_and_remote_result() {
    let (result, _, stats) = run_fixture(
        Case::Complete {
            snapshots: 2,
            delay_first_frame: true,
        },
        Duration::ZERO,
    );
    assert_eq!(result, ResultCode::Exited(0));
    assert!(stats.polls_before_first_frame >= 3);
    assert!(stats.pending_on_close);
}

#[test]
fn pending_ui_cannot_approve_and_does_not_extend_the_deadline() {
    let (result, _, stats) = run_fixture(Case::DeadlineBeforeApproval, Duration::ZERO);
    assert_eq!(result, ResultCode::Denied);
    assert!(stats.pending_on_close);
}

#[test]
fn revocation_interrupts_the_remote_wait_without_a_ui_reply() {
    let (result, _, stats) = run_fixture(Case::Revoke, Duration::ZERO);
    assert_eq!(result, ResultCode::Unknown);
    assert!(stats.pending_on_close);
}

#[test]
fn daemon_disconnect_interrupts_a_pending_ui_reply() {
    let (result, _, stats) = run_fixture(Case::Disconnect, Duration::ZERO);
    assert_eq!(result, ResultCode::Unknown);
    assert!(stats.pending_on_close);
}

#[test]
fn renderer_shutdown_interrupts_a_pending_ui_reply() {
    assert_eq!(
        run_fixture(Case::RendererExit, Duration::ZERO).0,
        ResultCode::Unknown
    );
}

#[test]
fn ui_exit_before_approval_never_sends() {
    assert_eq!(
        run_fixture(Case::ExitBeforeApproval, Duration::ZERO).0,
        ResultCode::Denied
    );
}

#[test]
fn closing_or_disconnecting_the_ui_stops_the_remote_wait() {
    for case in [Case::CloseUi, Case::DisconnectUi] {
        assert_eq!(run_fixture(case, Duration::ZERO).0, ResultCode::Unknown);
    }
}

#[test]
fn release_waits_for_ui_loop_return_and_ssh_cleanup() {
    let (result, commands, _) = run_fixture(complete(2), Duration::ZERO);
    assert_eq!(result, ResultCode::Exited(0));
    assert!(matches!(commands.last(), Some(Command::Release { .. })));
}

#[test]
fn startup_keeps_polling_and_a_late_ui_cannot_extend_the_deadline() {
    let (result, commands, _) = run_fixture(Case::DeadlineBeforeReady, Duration::ZERO);
    assert_eq!(result, ResultCode::Denied);
    assert!(
        commands
            .iter()
            .filter(|c| matches!(c, Command::Poll))
            .count()
            >= 2
    );
}

#[test]
fn ssh_startup_does_not_consume_the_monitor_lease() {
    assert_eq!(
        run_fixture(complete(2), Duration::from_millis(1200)).0,
        ResultCode::Exited(0)
    );
}

#[test]
fn a_partial_approval_is_inconclusive_and_cannot_be_sent_again() {
    struct PartialWriter(Vec<u8>);
    impl Write for PartialWriter {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.0.is_empty() {
                self.0.extend_from_slice(&bytes[..3]);
                Ok(3)
            } else {
                Err(io::ErrorKind::BrokenPipe.into())
            }
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut writer = PartialWriter(Vec::new());
    let mut sent = false;
    assert!(write_approval(&mut sent, &mut writer, "approve fixture").is_err());
    assert!(sent, "a partial send must resolve as Unknown, not Denied");
    assert_eq!(writer.0, b"app");
    assert_eq!(
        write_approval(&mut sent, &mut writer, "approve fixture")
            .unwrap_err()
            .kind(),
        io::ErrorKind::PermissionDenied
    );
    assert_eq!(writer.0, b"app");
}

#[test]
fn complete_result_requires_clean_eof_and_successful_helper_exit() {
    for mode in ["normal", "extra", "abnormal"] {
        let mut link = connection_mode(Duration::ZERO, mode, None, None);
        link.write("0").unwrap();
        let until = Instant::now() + FIXTURE_TIMEOUT;
        while !link.ready().unwrap() {
            assert!(Instant::now() < until);
            thread::yield_now();
        }
        let result = link.result();
        if mode == "normal" {
            assert_eq!(result.unwrap(), ResultCode::Exited(0));
        } else {
            assert!(
                !matches!(result, Ok(ResultCode::Exited(_))),
                "mode {mode}: {result:?}"
            );
        }
    }
}
