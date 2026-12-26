//! Request-local keyring dialogs. GCR retains ownership of the secret exchange.
use super::*;

#[derive(Clone, Copy)]
pub enum Kind {
    Unlock,
    Create,
    Confirm,
}

pub struct Prompt {
    pub kind: Kind,
    pub title: String,
    pub message: String,
    pub description: String,
    pub warning: String,
    pub continue_label: String,
    pub cancel_label: String,
}

pub enum Response<'a> {
    Password(&'a std::ffi::CStr),
    Confirmed,
}

pub struct Answer {
    value: CredentialAnswer,
    lease: Arc<lease::LeaseSignals>,
    cancelled: Arc<dyn Fn() -> bool + Send + Sync>,
    ended: Arc<AtomicBool>,
    sent: mpsc::Sender<()>,
}

impl Answer {
    /// Invoke GCR only while the original request and display lease remain live.
    pub fn respond(self, send: impl FnOnce(Response<'_>) -> bool) -> bool {
        let active = || !(self.cancelled)() && !self.ended.load(Ordering::Acquire);
        if !active()
            || self.lease.revoked.load(Ordering::Acquire)
            || !self.lease.validate(false)
            || !active()
        {
            return false;
        }
        let delivered = match self.value {
            CredentialAnswer::Secret(value) => value.expose_secret(|value| {
                crate::memory::with_polkit_value(value, |value| {
                    active()
                        && !self.lease.revoked.load(Ordering::Acquire)
                        && send(Response::Password(value))
                })
                .unwrap_or(false)
            }),
            CredentialAnswer::Confirmed => {
                active() && !self.lease.revoked.load(Ordering::Acquire) && send(Response::Confirmed)
            }
            CredentialAnswer::Cancelled => false,
        };
        delivered && self.sent.send(()).is_ok()
    }
}

pub struct Session {
    replies: mpsc::Receiver<CredentialAnswer>,
    sent: Option<mpsc::Sender<()>>,
    lease: Arc<std::sync::OnceLock<Arc<lease::LeaseSignals>>>,
    cancelled: Arc<dyn Fn() -> bool + Send + Sync>,
    ended: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Session {
    /// Start one dialog in its dedicated process. Rune's quit state is global,
    /// so a broker must create a fresh process for the next dialog.
    pub fn start(
        ui: RuneUi,
        prompt: Prompt,
        cancelled: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        Self::start_render(ui, prompt, cancelled, render_dialog)
    }

    fn start_render(
        ui: RuneUi,
        prompt: Prompt,
        cancelled: impl Fn() -> bool + Send + Sync + 'static,
        render: fn(
            OverlayState,
            keyveil_core::Overlay,
            Arc<lease::LeaseSignals>,
            Delivery,
            Arc<AtomicBool>,
        ),
    ) -> Self {
        let cancelled: Arc<dyn Fn() -> bool + Send + Sync> = Arc::new(cancelled);
        let inactive = cancelled.clone();
        let ended = Arc::new(AtomicBool::new(false));
        let stop = ended.clone();
        let ready = Arc::new(AtomicBool::new(false));
        let shown = ready.clone();
        let lease = Arc::new(std::sync::OnceLock::new());
        let current = lease.clone();
        let (reply, replies) = mpsc::channel();
        let (sent, delivered) = mpsc::channel();
        let worker = thread::spawn(move || {
            let mut view = prepare(&ui, prompt);
            view.await_delivery = true;
            lease::agent(
                &ui.socket,
                || inactive() || stop.load(Ordering::Acquire),
                |signals| {
                    let _ = current.set(signals.clone());
                    render(
                        view,
                        ui.output.clone(),
                        signals,
                        Delivery {
                            source: "GNOME Keyring".into(),
                            answer: reply,
                            sent: delivered,
                        },
                        shown.clone(),
                    );
                    None::<()>
                },
            );
            stop.store(true, Ordering::Release);
            shown.store(false, Ordering::Release);
        });
        Self {
            replies,
            sent: Some(sent),
            lease,
            cancelled,
            ended,
            ready,
            worker: Some(worker),
        }
    }

    /// True after an interactive frame has actually been presented.
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
            && !self.ended.load(Ordering::Acquire)
            && !(self.cancelled)()
    }

    pub fn poll(&mut self) -> Result<Option<Answer>, std::io::ErrorKind> {
        if (self.cancelled)() || self.ended.load(Ordering::Acquire) {
            return Err(std::io::ErrorKind::Interrupted);
        }
        match self.replies.try_recv() {
            Ok(value @ (CredentialAnswer::Secret(_) | CredentialAnswer::Confirmed)) => {
                let lease = self
                    .lease
                    .get()
                    .ok_or(std::io::ErrorKind::Interrupted)?
                    .clone();
                let sent = self.sent.take().ok_or(std::io::ErrorKind::Interrupted)?;
                Ok(Some(Answer {
                    value,
                    lease,
                    cancelled: self.cancelled.clone(),
                    ended: self.ended.clone(),
                    sent,
                }))
            }
            Ok(CredentialAnswer::Cancelled) | Err(mpsc::TryRecvError::Disconnected) => {
                Err(std::io::ErrorKind::Interrupted)
            }
            Err(mpsc::TryRecvError::Empty) => Ok(None),
        }
    }
}

fn render_dialog(
    view: OverlayState,
    output: keyveil_core::Overlay,
    signals: Arc<lease::LeaseSignals>,
    delivery: Delivery,
    ready: Arc<AtomicBool>,
) {
    run_panel(view, output, move |handle, stopped| {
        let answer = monitor(&signals.revoked, stopped, |snapshot| {
            if signals.take_focus() {
                ui::focus(handle);
            }
            let flag = signals.clone();
            let ready = ready.clone();
            handle.update_if(move |state, context| {
                let invalid = flag.revoked.load(Ordering::Acquire);
                let observe = !invalid && !ready.load(Ordering::Acquire);
                if observe {
                    let interactive = ui::input_ready(state);
                    context.after_presented(move |state: &mut OverlayState, outcome, _| {
                        if interactive
                            && matches!(outcome, ui::PresentedOutcome::Presented(Some(_)))
                            && ui::input_ready(state)
                        {
                            ready.store(true, Ordering::Release);
                        }
                    });
                }
                let _ = snapshot.send(completion(state, invalid));
                invalid || observe
            });
        });
        ready.store(false, Ordering::Release);
        handle.release_keys();
        if let Some(answer @ (CredentialAnswer::Secret(_) | CredentialAnswer::Confirmed)) = answer
            && signals.continue_notification()
            && delivery.answer.send(answer).is_ok()
        {
            let mut sent = false;
            monitor(&signals.revoked, stopped, |snapshot| {
                let mut acknowledge = None;
                if !sent {
                    match delivery.sent.try_recv() {
                        Ok(()) => {
                            sent = true;
                            acknowledge = Some(delivery.source.clone());
                        }
                        Err(mpsc::TryRecvError::Empty) => (),
                        Err(mpsc::TryRecvError::Disconnected) => {
                            let _ = snapshot.send(DialogStatus::Finished(None));
                            return;
                        }
                    }
                }
                handle.update_if(move |state, _| {
                    if let Some(source) = &acknowledge {
                        state.acknowledge(source);
                    }
                    let _ = snapshot.send(completion(state, false));
                    acknowledge.is_some()
                });
            });
        }
        None
    });
}

impl Drop for Session {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
        self.sent.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn prepare(ui: &RuneUi, prompt: Prompt) -> OverlayState {
    let scene = if matches!(prompt.kind, Kind::Confirm) {
        Scene::Confirm
    } else {
        Scene::Secret
    };
    let mut view = ui.prepare(
        scene,
        "GNOME Keyring",
        pinentry::Prompt {
            description: [prompt.title, prompt.message, prompt.description]
                .into_iter()
                .filter(|value| !value.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            error: prompt.warning,
            ok: prompt.continue_label,
            cancel: prompt.cancel_label,
            ..Default::default()
        },
    );
    if matches!(prompt.kind, Kind::Create) {
        view.repeat_label = Some(
            if view.japanese {
                "再入力"
            } else {
                "Repeat password"
            }
            .into(),
        );
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn delivery_rechecks_the_lease_and_the_original_request() {
        use keyveil_daemon::{Command, Manager, read_frame};
        use std::{
            io::{BufReader, Write},
            os::unix::net::UnixListener,
        };
        for loss in [0, 1, 2] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("daemon.sock");
            let listener = UnixListener::bind(&path).unwrap();
            let locked = Arc::new(AtomicBool::new(false));
            let lock = locked.clone();
            let server = thread::spawn(move || {
                let (stream, _) = listener.accept().unwrap();
                stream
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let mut peer = BufReader::new(stream);
                let mut manager = Manager::default();
                while let Ok(frame) = read_frame(&mut peer) {
                    manager.set_locked(lock.load(Ordering::Acquire));
                    let command: Command = serde_json::from_slice(&frame).unwrap();
                    let released = matches!(
                        command,
                        Command::Release { .. } | Command::FinishInteraction { .. }
                    );
                    let event = manager.command(1, command, 0);
                    writeln!(peer.get_mut(), "{}", serde_json::to_string(&event).unwrap()).unwrap();
                    if released {
                        break;
                    }
                }
            });
            let ui = RuneUi::new(path, Theme::default(), Default::default());
            let render = |_,
                          _,
                          signals: Arc<lease::LeaseSignals>,
                          delivery: Delivery,
                          _: Arc<AtomicBool>| {
                assert!(signals.continue_notification());
                delivery
                    .answer
                    .send(CredentialAnswer::Secret(SecretString::from(
                        "public-fixture",
                    )))
                    .unwrap();
                let _ = delivery.sent.recv_timeout(Duration::from_secs(3));
            };
            let cancelled = Arc::new(AtomicBool::new(false));
            let invalid = cancelled.clone();
            let mut session = Session::start_render(
                ui,
                Prompt {
                    kind: Kind::Unlock,
                    title: String::new(),
                    message: String::new(),
                    description: String::new(),
                    warning: String::new(),
                    continue_label: String::new(),
                    cancel_label: String::new(),
                },
                move || invalid.load(Ordering::Acquire),
                render,
            );
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            let answer = loop {
                if let Some(answer) = session.poll().unwrap() {
                    break answer;
                }
                assert!(std::time::Instant::now() < deadline);
                thread::sleep(Duration::from_millis(5));
            };
            if loss == 1 {
                locked.store(true, Ordering::Release);
            }
            if loss == 2 {
                cancelled.store(true, Ordering::Release);
            }
            let called = AtomicBool::new(false);
            let sent = answer.respond(|response| {
                called.store(true, Ordering::Release);
                match response {
                    Response::Password(value) => assert_eq!(value.to_bytes(), b"public-fixture"),
                    Response::Confirmed => panic!("password request returned confirmation"),
                }
                true
            });
            assert_eq!(called.load(Ordering::Acquire), loss == 0);
            assert_eq!(sent, loss == 0);
            drop(session);
            server.join().unwrap();
        }
    }

    #[test]
    fn revoked_and_cancelled_answers_never_invoke_gcr() {
        for revoked in [false, true] {
            let lease = Arc::new(lease::LeaseSignals::default());
            lease.revoked.store(revoked, Ordering::Release);
            let answer = Answer {
                value: CredentialAnswer::Secret(SecretString::from("public-fixture")),
                lease,
                cancelled: Arc::new(move || !revoked),
                ended: Arc::new(AtomicBool::new(false)),
                sent: mpsc::channel().0,
            };
            assert!(!answer.respond(|_| panic!("returned an invalid request's input")));
        }
    }
}
