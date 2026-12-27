//! Drive the production owner with the real lease socket and a controlled UI.
use super::*;
use crate::request::PanelEvent;
use keyveil_daemon::{Command, Event as Reply, read_frame};
use std::{
    cell::RefCell,
    io::{BufReader, Write},
    os::unix::net::UnixListener,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};

const WAIT: Duration = Duration::from_secs(4);

struct Panel {
    peer: RefCell<std::os::unix::net::UnixStream>,
    pending: RefCell<Option<mpsc::Sender<Snapshot>>>,
    result: Option<i32>,
}

impl LocalPanel for Panel {
    fn snapshot(&self, reply: mpsc::Sender<Snapshot>, _: Option<Option<keyveil_daemon::Status>>) {
        if let Some(code) = self.result {
            assert!(
                self.pending.replace(Some(reply)).is_none(),
                "duplicate UI request"
            );
            self.peer
                .borrow_mut()
                .write_all(&(code << 8).to_ne_bytes())
                .unwrap();
        } else {
            self.dismiss(reply);
        }
    }
    fn present(&self, _: u64, _: PresentationGate, _: mpsc::Sender<UiEvent>) {
        panic!("a closed panel cannot present")
    }
    fn render(&self, effect: UiEffect, feedback: mpsc::Sender<UiEvent>) {
        match effect {
            UiEffect::ShowRunning => {
                assert!(self.pending.borrow().is_some());
                feedback
                    .send(UiEvent::RunningPresented(Instant::now()))
                    .unwrap();
            }
            UiEffect::ShowResult(view) => {
                assert_eq!(view.code, self.result);
                self.dismiss(self.pending.take().unwrap());
            }
            _ => panic!("unexpected UI effect: {effect:?}"),
        }
    }
}

impl Panel {
    fn dismiss(&self, reply: mpsc::Sender<Snapshot>) {
        let mut state = OverlayState::new(Scene::Running);
        state.theme.animation = false;
        state.event(keyveil_overlay::Event::Close);
        reply.send(Snapshot::capture(&mut state)).unwrap();
    }
}

#[test]
fn a_pending_snapshot_cannot_block_completion_or_release_an_unconfirmed_plugin() {
    for result in [Some(0), Some(7), None] {
        let tmp = tempfile::tempdir().unwrap();
        let socket = tmp.path().join("daemon.sock");
        let (lease, daemon) = crate::display::regression::monitored_lease(tmp.path());
        let (execution, peer) = crate::execution::tests::launched(tmp.path(), true);
        let coordinator =
            crate::request::tests::committed(Instant::now() - Duration::from_secs(115));
        let (open, _requested) = mpsc::channel();
        let (events, panels) = mpsc::channel();
        let exited = events.clone();
        events
            .send(PanelEvent::Ready {
                panel: Panel {
                    peer: RefCell::new(peer),
                    pending: RefCell::new(None),
                    result,
                },
                close: Box::new(move || exited.send(PanelEvent::Exited).unwrap()),
            })
            .unwrap();
        let mut local = Local::new(
            "request".into(),
            u64::MAX,
            execution,
            &socket,
            lease.approver(),
        );
        let owner = Runtime::new(coordinator, lease, open, panels);
        local.grant = Some(tmp.path().join("request.permit"));
        let report = local.run(owner);
        let (_, released) = daemon.join().unwrap();
        assert_eq!(report.code, result);
        assert_eq!(report.stopped, result.is_some());
        assert_eq!(released, report.stopped);
        assert!(!tmp.path().join("request.permit").exists());
    }
}

#[test]
fn a_failed_open_withdraws_the_permit_before_release_and_records_unavailability() {
    let tmp = tempfile::tempdir().unwrap();
    let socket = tmp.path().join("daemon.sock");
    let permit = tmp.path().join("request.permit");
    let listener = UnixListener::bind(&socket).unwrap();
    let client = Client::connect(&socket).unwrap();
    let (peer, _) = listener.accept().unwrap();
    peer.set_read_timeout(Some(WAIT)).unwrap();
    let mut peer = BufReader::new(peer);
    let deadline = Instant::now() + WAIT;
    let spec = Spec::new("request".into(), Kind::AgentSudo, deadline, TICK, TICK).unwrap();
    let wall = spec.deadline_ms();
    let lease = LeaseSession::start(client, spec).unwrap();
    let (open, requested) = mpsc::channel();
    let (events, panels) = mpsc::channel::<PanelEvent<Panel>>();
    let exited = Arc::new(AtomicBool::new(false));
    let ui_exited = exited.clone();
    let ui = thread::spawn(move || {
        requested.recv_timeout(WAIT).unwrap();
        ui_exited.store(true, Ordering::Release);
        events.send(PanelEvent::Exited).unwrap();
    });
    let daemon = thread::spawn(move || {
        loop {
            let command =
                serde_json::from_slice::<Command>(&read_frame(&mut peer).unwrap()).unwrap();
            let reply = match command {
                Command::Request { id, .. } => {
                    std::fs::write(&permit, []).unwrap();
                    Reply::Granted { id }
                }
                Command::Poll => Reply::Granted {
                    id: "request".into(),
                },
                Command::Release { id } if id == "request" => {
                    assert!(exited.load(Ordering::Acquire));
                    assert!(!permit.exists());
                    Reply::Idle
                }
                _ => panic!("unexpected command: {command:?}"),
            };
            writeln!(peer.get_mut(), "{}", serde_json::to_string(&reply).unwrap()).unwrap();
            if reply == Reply::Idle {
                break;
            }
        }
    });
    let invocation = keyveil_agent::Invocation::parse(
        &[
            "--impact",
            "test",
            "--",
            std::env::current_exe().unwrap().to_str().unwrap(),
        ]
        .map(str::to_owned),
        std::env::current_dir().unwrap(),
    )
    .unwrap();
    let approver = lease.approver();
    let owner = Runtime::new(
        RequestCoordinator::new(Route::Local, deadline),
        lease,
        open,
        panels,
    );
    let report = Local::new(
        "request".into(),
        wall,
        Execution::new(invocation, false),
        &socket,
        approver,
    )
    .run(owner);
    ui.join().unwrap();
    daemon.join().unwrap();
    assert_eq!(report.reason, Some(Reason::Unavailable));
    assert!(report.stopped);
}

#[test]
#[ignore = "requires a disposable Wayland session and an isolated keyveild"]
fn isolated_held_request_withdraws_before_launch() {
    use keyveil_daemon::{State, StatusClient};
    use std::os::unix::net::UnixStream;
    let root = std::env::var_os("XDG_RUNTIME_DIR").unwrap();
    assert_eq!(
        Some(root.clone()),
        std::env::var_os("KEYVEIL_ISOLATED_RUNTIME")
    );
    assert!(std::path::Path::new(&root).starts_with("/tmp"));
    let socket = keyveil_daemon::socket_path().unwrap();
    let id = keyveil_daemon::new_request_id().unwrap();
    let permit = socket.parent().unwrap().join(format!("{id}.permit"));
    let invocation = keyveil_agent::Invocation::parse(
        &[
            "--impact",
            "isolated",
            "--",
            std::env::current_exe().unwrap().to_str().unwrap(),
        ]
        .map(str::to_owned),
        std::env::current_dir().unwrap(),
    )
    .unwrap();
    let mut state = OverlayState::new(Scene::Agent);
    // The held UI cannot produce a launch permit. No elevation service is used.
    state.command = "isolated".into();
    state.collapsed = true;
    let mut execution = Execution::new(invocation, true);
    let (client, caller) = UnixStream::pair().unwrap();
    execution.control = Some(Arc::new(client));
    let (watched, path) = (socket.clone(), permit.clone());
    let withdraw = thread::spawn(move || {
        let until = Instant::now() + WAIT;
        while !path.exists() {
            assert!(Instant::now() < until);
            thread::sleep(TICK);
        }
        thread::sleep(Duration::from_millis(900));
        let status = StatusClient::connect(&watched, false)
            .unwrap()
            .read()
            .unwrap();
        assert_eq!(status.state, State::Active);
        assert_eq!(status.kind, Some(Kind::AgentSudo));
        drop(caller);
    });
    let report = show(
        id,
        state,
        keyveil_core::Config::load().unwrap().overlay,
        execution,
    );
    withdraw.join().unwrap();
    assert_eq!(report.reason, Some(Reason::User));
    assert_eq!(report.code, None);
    assert!(report.stopped);
    assert!(!permit.exists());
    assert_eq!(
        StatusClient::connect(&socket, false)
            .unwrap()
            .read()
            .unwrap()
            .state,
        State::Idle
    );
}
