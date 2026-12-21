//! End-to-end Focus and short Lock using a private session bus.
use super::*;
use keyveil_daemon::{State, StatusClient};
use keyveil_daemon_poc::fixture::Session;

pub(super) struct Fixture {
    _daemon: Process,
    session: Session,
    cli: PathBuf,
    socket: PathBuf,
    sleep: bool,
}
impl Fixture {
    pub fn start(
        root: &Path,
        askpass: &Command,
        client: &impl Fn(&Path) -> Command,
        sleep: bool,
    ) -> Self {
        let dir = Path::new(askpass.get_program()).parent().unwrap();
        fs::set_permissions(root.join("keyveil"), fs::Permissions::from_mode(0o700)).unwrap();
        let session = Session::start(root).unwrap();
        let mut command = client(&dir.join("keyveild"));
        session.configure(&mut command, root);
        let daemon = Process(command.spawn().unwrap());
        let fixture = Self {
            sleep,
            _daemon: daemon,
            session,
            cli: dir.join("keyveil"),
            socket: root.join("keyveil/daemon.sock"),
        };
        await_value(|| fixture.socket.exists().then_some(()));
        fixture.verify_idle(client);
        fixture
    }
    fn state(&self) -> State {
        StatusClient::connect(&self.socket, false)
            .unwrap()
            .read()
            .unwrap()
            .state
    }
    pub fn focus(&self, client: &impl Fn(&Path) -> Command) {
        assert_eq!(self.state(), State::Active);
        assert!(client(&self.cli).arg("focus").status().unwrap().success());
    }
    pub fn revoke(&self) {
        let mut watch = StatusClient::connect(&self.socket, true).unwrap();
        let stream = watch.shutdown_handle().unwrap();
        let mut previous = None;
        let mut next = || {
            let deadline = Instant::now() + Duration::from_secs(3);
            loop {
                let remaining = deadline.saturating_duration_since(Instant::now());
                assert!(!remaining.is_zero(), "missing state transition");
                stream.set_read_timeout(Some(remaining)).unwrap();
                let state = watch.read().unwrap().state;
                // The elapsed time can change while the lease is still revoked.
                if previous.as_ref() != Some(&state) {
                    previous = Some(state.clone());
                    break state;
                }
            }
        };
        assert_eq!(next(), State::Active);
        if self.sleep {
            self.session.prepare_for_sleep(true).unwrap();
            assert_eq!(next(), State::Locked);
            return;
        }
        self.session.lock().unwrap();
        assert_eq!(next(), State::Locked);
        // The client can release before the next unlocked snapshot.
        match next() {
            State::Revoked => assert_eq!(next(), State::Idle),
            State::Idle => (),
            state => panic!("unexpected post-lock state: {state:?}"),
        }
        println!("lock_observed=true lease_returned=true");
    }
    pub fn verify_return(&self, client: &impl Fn(&Path) -> Command) {
        if self.sleep {
            assert_eq!(self.state(), State::Locked);
            assert_eq!(
                client(&self.cli).arg("focus").status().unwrap().code(),
                Some(1)
            );
            self.session.prepare_for_sleep(false).unwrap();
        }
        self.verify_idle(client);
        println!("sleep={} focus_rejected_after_return=true", self.sleep);
    }
    fn verify_idle(&self, client: &impl Fn(&Path) -> Command) {
        await_value(|| (self.state() == State::Idle).then_some(()));
        assert_eq!(
            client(&self.cli).arg("focus").status().unwrap().code(),
            Some(1)
        );
    }
}
