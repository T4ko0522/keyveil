//! A single interaction lease spans the entire native session. GLib never
//! waits for input inside a signal handler.
use super::*;
use std::time::Instant;

fn notice_time(rx: &mpsc::Receiver<(u64, Instant)>, generation: u64) -> Option<Instant> {
    rx.try_iter()
        .find_map(|(id, time)| (id == generation).then_some(time))
}

#[derive(Clone, Copy)]
pub enum Step {
    Info,
    Error,
    Input(bool),
}

fn apply(view: &mut OverlayState, context: &str, text: &str, step: Step) {
    if view.closed {
        return;
    }
    drop(view.take_answer());
    view.secret.clear_and_hide();
    view.details = format!("{context}\n{text}");
    view.heading = Some("Polkit".into());
    view.scene = match step {
        Step::Info => Scene::Information,
        Step::Error => Scene::Error,
        Step::Input(_) => Scene::Secret,
    };
    let echo = matches!(step, Step::Input(true));
    view.password_feedback = if echo {
        PasswordFeedback::Echo
    } else {
        PasswordFeedback::Masked
    };
    view.secret.set_revealed(echo);
    view.await_delivery = true;
}

struct Update {
    step: Step,
    text: String,
    generation: u64,
}

pub struct Answer {
    lease: Arc<lease::LeaseSignals>,
    value: SecretString,
}

impl Answer {
    pub fn respond(self, send: impl FnOnce(&std::ffi::CStr) -> bool) -> bool {
        if self.lease.revoked.load(Ordering::Acquire) || !self.lease.validate(false) {
            return false;
        }
        self.value.expose_secret(|value| {
            crate::memory::with_polkit_value(value, |copy| {
                !self.lease.revoked.load(Ordering::Acquire) && send(copy)
            })
            .unwrap_or(false)
        })
    }
}

pub struct Conversation {
    send: mpsc::Sender<Update>,
    generation: u64,
    input: bool,
    notice: bool,
    shown: mpsc::Receiver<(u64, Instant)>,
    replies: mpsc::Receiver<(u64, Answer)>,
    ended: Arc<AtomicBool>,
    lease: Arc<std::sync::OnceLock<Arc<lease::LeaseSignals>>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Conversation {
    pub fn start(
        ui: RuneUi,
        context: String,
        cancelled: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Self {
        let (send, updates) = mpsc::channel::<Update>();
        let (reply, replies) = mpsc::channel();
        let (presented, shown) = mpsc::channel();
        let ended = Arc::new(AtomicBool::new(false));
        let stop = ended.clone();
        let lease = Arc::new(std::sync::OnceLock::new());
        let current = lease.clone();
        let worker = thread::spawn(move || {
            let inactive = || cancelled() || stop.load(Ordering::Acquire);
            let mut view = ui.prepare(Scene::Information, "Polkit", Prompt::default());
            let mut generation = loop {
                if inactive() {
                    return;
                }
                match updates.recv_timeout(Duration::from_millis(20)) {
                    Ok(update) => {
                        apply(&mut view, &context, &update.text, update.step);
                        break update.generation;
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    Err(_) => (),
                }
            };
            lease::agent(&ui.socket, inactive, |lease| {
                let _ = current.set(lease.clone());
                let end = stop.clone();
                run_panel(view, ui.output.clone(), move |handle, stopped| {
                    let mut requested = 0;
                    while !end.load(Ordering::Acquire)
                        && !lease.revoked.load(Ordering::Acquire)
                        && matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty))
                    {
                        if lease.take_focus() {
                            ui::focus(handle);
                        }
                        let update = updates.try_iter().last();
                        if let Some(update) = &update {
                            generation = update.generation;
                        }
                        let (tx, rx) = mpsc::channel();
                        let message = update.map(|u| (context.clone(), u));
                        let on_present = (requested != generation).then(|| presented.clone());
                        handle.update_if(move |state, context| {
                            if let Some((context, update)) = &message {
                                apply(state, context, &update.text, update.step);
                            }
                            let observe = on_present.is_some() && ui::notice_visible(state);
                            if let Some(presented) = on_present.filter(|_| observe) {
                                context.after_presented(move |s: &mut OverlayState, outcome, _| {
                                    if matches!(outcome, ui::PresentedOutcome::Presented(Some(_)))
                                        && ui::notice_visible(s)
                                    {
                                        let _ = presented.send((generation, Instant::now()));
                                    }
                                });
                            }
                            let _ = tx.send((state.closed, state.take_answer(), observe));
                            message.is_some() || observe
                        });
                        match rx.recv_timeout(Duration::from_secs(2)) {
                            Ok((false, Some(CredentialAnswer::Secret(value)), _)) => {
                                handle.release_keys();
                                if lease.revoked.load(Ordering::Acquire)
                                    || end.load(Ordering::Acquire)
                                    || reply
                                        .send((
                                            generation,
                                            Answer {
                                                value,
                                                lease: lease.clone(),
                                            },
                                        ))
                                        .is_err()
                                {
                                    break;
                                }
                            }
                            Ok((false, None, true)) => requested = generation,
                            Ok((false, None, false)) => (),
                            _ => break,
                        }
                        thread::sleep(Duration::from_millis(20));
                    }
                    end.store(true, Ordering::Release);
                    None
                })
            });
            stop.store(true, Ordering::Release);
        });
        Self {
            send,
            generation: 0,
            input: false,
            notice: false,
            shown,
            replies,
            ended,
            lease,
            worker: Some(worker),
        }
    }

    pub fn update(&mut self, step: Step, text: String) {
        self.generation += 1;
        self.input = matches!(step, Step::Input(_));
        self.notice = !self.input;
        if self
            .send
            .send(Update {
                step,
                text,
                generation: self.generation,
            })
            .is_err()
        {
            self.ended.store(true, Ordering::Release);
        }
    }

    // Never block a signal handler or wait for a confirmation. Give only a
    // terminal notice time to be seen, bounded even if presentation fails.
    pub fn finish(&self, authorized: bool, cancelled: impl Fn() -> bool) -> bool {
        let active = || !self.ended.load(Ordering::Acquire) && !cancelled();
        if !active()
            || (self.notice && !self.finish_notice(&cancelled))
            || !authorized
            || self.input
        {
            return false;
        }
        // A closing panel may race with completed(true) even after a valid
        // answer. Check its original lease once more before reporting success.
        (self.generation == 0
            || self.lease.get().is_some_and(|lease| {
                !lease.revoked.load(Ordering::Acquire) && lease.validate(false)
            }))
            && active()
    }

    fn finish_notice(&self, cancelled: impl Fn() -> bool) -> bool {
        if !self.notice {
            return true;
        }
        let limit = Instant::now() + Duration::from_secs(2);
        let mut shown = None;
        while !self.ended.load(Ordering::Acquire) && !cancelled() && Instant::now() < limit {
            shown = shown.or_else(|| notice_time(&self.shown, self.generation));
            if shown.is_some_and(|at| at.elapsed() >= Duration::from_millis(850)) {
                break;
            }
            thread::sleep(Duration::from_millis(15));
        }
        shown.is_some()
    }

    pub fn poll(&mut self) -> Result<Option<Answer>, std::io::ErrorKind> {
        if self.ended.load(Ordering::Acquire) {
            return Err(std::io::ErrorKind::Interrupted);
        }
        loop {
            match self.replies.try_recv() {
                Ok((generation, answer)) if self.input && generation == self.generation => {
                    self.input = false;
                    return Ok(Some(answer));
                }
                Ok(_) => (),
                Err(mpsc::TryRecvError::Empty) => return Ok(None),
                Err(_) => return Err(std::io::ErrorKind::Interrupted),
            }
        }
    }
}

impl Drop for Conversation {
    fn drop(&mut self) {
        self.ended.store(true, Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture_input(session: &mut Conversation, echo: bool) -> Answer {
        let (label, command) = if echo {
            ("Name", "echo")
        } else {
            ("PIN", "masked")
        };
        let (generation, _) = session.shown.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(generation, session.generation);
        session.update(Step::Input(echo), label.into());
        assert!(!session.finish(true, || false));
        println!("\nFIXTURE {command}");
        let started = Instant::now();
        loop {
            if let Some(answer) = session.poll().unwrap() {
                return answer;
            }
            assert!(
                started.elapsed() < Duration::from_secs(5),
                "missing {label} response"
            );
            thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    #[ignore = "requires a disposable Wayland session and an isolated keyveild"]
    fn isolated_final_notices_and_withdrawal() {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap();
        assert_eq!(
            Some(runtime.clone()),
            std::env::var_os("KEYVEIL_ISOLATED_RUNTIME")
        );
        assert!(std::path::Path::new(&runtime).starts_with("/tmp"));
        crate::memory::protect().unwrap();
        let Ok(case) = std::env::var("KEYVEIL_TEST_CONVERSATION") else {
            // The broker starts each conversation in a fresh process. Share only the
            // test compositor and daemon, and check that the next lease is usable.
            for case in ["notice", "retry", "lock", "withdraw", "notice"] {
                use std::io::{BufRead, BufReader};
                let mut child = std::process::Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--exact",
                        "display::polkit::tests::isolated_final_notices_and_withdrawal",
                        "--ignored",
                        "--nocapture",
                        "--test-threads=1",
                    ])
                    .env("KEYVEIL_TEST_CONVERSATION", case)
                    .stdout(std::process::Stdio::piped())
                    .spawn()
                    .unwrap();
                let mut completed = false;
                for line in BufReader::new(child.stdout.take().unwrap()).lines() {
                    let line = line.unwrap();
                    if line.starts_with("FIXTURE ") {
                        println!("\n{line}");
                    }
                    completed |= line == format!("COMPLETED {case}");
                }
                assert!(
                    child.wait().unwrap().success() && completed,
                    "failed case: {case}"
                );
            }
            return;
        };
        let mut session = Conversation::start(RuneUi::load().unwrap(), "Fixture".into(), || false);
        if case == "retry" || case == "lock" {
            session.update(Step::Info, "Touch".into());
            let answer = fixture_input(&mut session, false);
            if case == "lock" {
                println!("\nFIXTURE lock");
                let started = Instant::now();
                while !answer.lease.revoked.load(Ordering::Acquire) {
                    assert!(started.elapsed() < Duration::from_secs(5));
                    thread::sleep(Duration::from_millis(20));
                }
                assert!(!answer.respond(|_| panic!("sent after lock")));
                assert!(!session.finish(true, || false));
                println!("\nCOMPLETED {case}");
                return;
            }
            assert!(answer.respond(|v| v.to_bytes() == b"a"));
            session.update(Step::Error, "Retry".into());
            let answer = fixture_input(&mut session, true);
            assert!(answer.respond(|v| v.to_bytes() == b"b"));
            assert!(session.poll().unwrap().is_none());
        }
        let started = Instant::now();
        session.update(Step::Info, "Final notice".into());
        let ok = session.finish(true, || {
            case == "withdraw" && started.elapsed() >= Duration::from_millis(150)
        });
        assert_eq!(ok, case != "withdraw");
        if ok {
            assert!(started.elapsed() >= Duration::from_millis(850));
            assert!(session.poll().unwrap().is_none());
        }
        println!("\nCOMPLETED {case}");
    }

    #[test]
    fn late_success_after_panel_close_or_revocation_is_rejected() {
        let lease = Arc::new(lease::LeaseSignals::default());
        let mut session = Conversation {
            send: mpsc::channel().0,
            generation: 0,
            input: false,
            notice: false,
            shown: mpsc::channel().1,
            replies: mpsc::channel().1,
            ended: Arc::new(AtomicBool::new(false)),
            lease: Arc::new(std::sync::OnceLock::new()),
            worker: None,
        };
        session.ended.store(true, Ordering::Release);
        assert!(!session.finish(true, || false));
        session.ended.store(false, Ordering::Release);
        session.generation = 1;
        lease.revoked.store(true, Ordering::Release);
        assert!(session.lease.set(lease).is_ok());
        assert!(!session.finish(true, || false));
        assert!(!session.finish(true, || true));
    }

    #[test]
    fn completion_waits_only_for_the_current_visible_notice() {
        let (tx, rx) = mpsc::channel();
        tx.send((1, std::time::Instant::now())).unwrap();
        assert!(notice_time(&rx, 2).is_none());
        tx.send((2, std::time::Instant::now())).unwrap();
        assert!(notice_time(&rx, 2).is_some());
    }

    #[test]
    fn queued_secret_is_rejected_after_revocation() {
        let lease = Arc::new(lease::LeaseSignals::default());
        let (tx, rx) = mpsc::channel();
        tx.send(Answer {
            lease: lease.clone(),
            value: "dummy".into(),
        })
        .unwrap();
        lease.revoked.store(true, Ordering::Release);
        assert!(!rx.recv().unwrap().respond(|_| panic!("late response")));
    }

    #[test]
    fn notices_never_wait_for_confirmation_and_requests_replace_input() {
        let mut view = OverlayState::new(Scene::Information);
        for (line, kind) in [
            ("Touch", Step::Info),
            ("PIN", Step::Input(false)),
            ("Retry", Step::Error),
            ("Name", Step::Input(true)),
        ] {
            apply(&mut view, "action", line, kind);
            assert!(view.secret.is_empty());
            assert_eq!(view.details, format!("action\n{line}"));
            assert_eq!(view.scene == Scene::Secret, matches!(kind, Step::Input(_)));
            assert_eq!(view.secret.is_revealed(), matches!(kind, Step::Input(true)));
            if view.scene == Scene::Secret {
                view.secret.insert("dummy");
            } else {
                view.submit_credential();
                assert!(view.take_answer().is_none());
            }
        }
        view.event(keyveil_overlay::Event::Close);
        apply(&mut view, "action", "late", Step::Input(true));
        assert!(view.closed && view.secret.is_empty());
    }
}
