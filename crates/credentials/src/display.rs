//! Request-local dialogs. The daemon only sees the display lease.
mod lease;
#[cfg(test)]
mod tests;

use crate::{
    askpass,
    pinentry::{self, Attempts, Prompt},
    signing::{Status, status},
};
use keyveil_core::{Theme, japanese};
use keyveil_overlay::{CredentialAnswer, CredentialOperation, OverlayState, Scene, ui};
use rune_edit::SecretString;
use std::{
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::Duration,
};

pub use keyveil_overlay::PasswordFeedback;

#[derive(Debug)]
pub enum PasswordAnswer {
    Secret(SecretString),
    Cancelled,
}

type Render =
    fn(OverlayState, keyveil_core::Overlay, Arc<lease::LeaseSignals>) -> Option<CredentialAnswer>;

pub struct SigningPanel {
    cancel: mpsc::Sender<()>,
    worker: thread::JoinHandle<()>,
}

impl SigningPanel {
    pub fn cancel(self) {
        let _ = self.cancel.send(());
        self.wait();
    }

    pub fn wait(self) {
        let _ = self.worker.join();
    }
}

struct Signing {
    reply: mpsc::Sender<SecretString>,
    stream: Arc<UnixStream>,
    canceled: mpsc::Receiver<()>,
}

pub struct RuneUi {
    socket: PathBuf,
    theme: Theme,
    output: keyveil_core::Overlay,
    render: Render,
}

impl RuneUi {
    /// Display a touch explicitly requested by the calling integration.
    pub fn touch_notification(&self, source: &str, cancelled: impl Fn() -> bool + Send) {
        let mut state = self.prepare(Scene::Touch, source, Prompt::default());
        state.heading = Some(if state.japanese {
            format!("{source} · キーにタッチ")
        } else {
            format!("{source} · Touch your security key")
        });
        lease::notice(&self.socket, true, cancelled, |signals| {
            (self.render)(state, self.output.clone(), signals);
        });
    }

    /// Display an OpenSSH notification until its caller cancels it.
    pub fn ssh_notification(&self, prompt: &str, cancelled: impl Fn() -> bool + Send) {
        if askpass::touch_requested(prompt) {
            self.touch_notification("SSH", cancelled);
        } else {
            let mut state = self.prepare(Scene::Running, "SSH", Prompt::default());
            state.heading = Some(if state.japanese {
                "SSH · 通知".into()
            } else {
                "SSH · Notification".into()
            });
            state.details = prompt.into();
            lease::notice(&self.socket, false, cancelled, |signals| {
                (self.render)(state, self.output.clone(), signals);
            });
        }
    }

    pub fn load() -> std::io::Result<Self> {
        let socket = keyveil_daemon::socket_path()?;
        let config = keyveil_core::Config::load()?;
        Ok(Self::new(socket, config.theme, config.overlay))
    }

    pub fn new(socket: PathBuf, theme: Theme, output: keyveil_core::Overlay) -> Self {
        Self {
            socket,
            theme,
            output,
            render: launch,
        }
    }
    pub fn operation_completed(&self, operation: CredentialOperation) {
        let state = OverlayState::completed_operation(operation, self.theme.clone(), japanese());
        lease::notify(&self.socket, |revoked| {
            (self.render)(state, self.output.clone(), revoked);
        });
    }

    pub(crate) fn signing_touch(&self, operation: CredentialOperation, stream: UnixStream) {
        let mut state = OverlayState::new(Scene::Running);
        state.theme = self.theme.clone();
        state.japanese = japanese();
        state.operation = Some(operation);
        state.wait_for_signing_touch();
        // Hand the channel from the queue monitor to the panel exactly once.
        let queued = std::sync::Mutex::new(Some((stream, None::<std::time::Instant>)));
        lease::notice(
            &self.socket,
            true,
            || {
                let mut pending = queued.lock().unwrap();
                let Some((stream, signed)) = pending.as_mut() else {
                    return false;
                };
                if let Some(at) = signed {
                    return at.elapsed() >= Duration::from_secs(5);
                }
                match status(stream) {
                    Status::Stopped => return true,
                    Status::Signed => *signed = Some(std::time::Instant::now()),
                    Status::Touch | Status::Waiting => {}
                }
                false
            },
            |signals| {
                let (stream, signed) = queued.lock().unwrap().take().unwrap();
                if signed.is_some() {
                    state.finish_operation();
                    (self.render)(state, self.output.clone(), signals);
                } else {
                    run_panel(state, self.output.clone(), move |handle, stopped| {
                        wait_for_signature(handle, &signals, stopped, &stream, None, false);
                        None
                    });
                }
            },
        );
    }

    fn prepare(&self, scene: Scene, source: &str, prompt: Prompt) -> OverlayState {
        let mut state = OverlayState::new(scene);
        state.theme = self.theme.clone();
        state.japanese = japanese();
        let ja = state.japanese;
        let title = match (prompt.attempts, ja) {
            (Attempts::Warning, true) => "⚠ 残り 2 回".into(),
            (Attempts::Warning, false) => "⚠ 2 attempts left".into(),
            (Attempts::Remaining(n), true) => format!("残り {n} 回"),
            (Attempts::Remaining(n), false) => format!("{n} attempts left"),
            (Attempts::Last, true) => "残り 1 回のため入力を停止".into(),
            (Attempts::Last, false) => "Input stopped · 1 attempt left".into(),
            (Attempts::Locked, true) => "PIN ロック".into(),
            (Attempts::Locked, false) => "PIN locked".into(),
            (Attempts::Unknown, _) => match (scene, ja) {
                (Scene::Confirm, true) => "確認",
                (Scene::Confirm, false) => "Confirm",
                (Scene::Secret, true) => "秘密入力",
                (Scene::Secret, false) => "Secret input",
                (_, true) => "通知",
                (_, false) => "Notification",
            }
            .into(),
        };
        state.heading = Some(format!("{source} · {title}"));
        let mut details = vec![prompt.error, prompt.description];
        if scene == Scene::Secret {
            state.secret_label = prompt.label;
            state.pin_notice = prompt.pin_notice;
        } else {
            details.push(prompt.label);
        }
        if scene == Scene::Confirm {
            state.confirm_label = prompt.ok;
            state.cancel_label = prompt.cancel;
        }
        state.details = details
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        state
    }

    pub fn signing_input(
        &self,
        prompt: Prompt,
        stream: Arc<UnixStream>,
    ) -> (Option<SecretString>, SigningPanel) {
        self.operation_input(prompt, stream, CredentialOperation::Gpg, std::io::stdout())
    }

    pub fn operation_input(
        &self,
        prompt: Prompt,
        stream: Arc<UnixStream>,
        operation: CredentialOperation,
        response: impl std::os::fd::AsFd + Send + 'static,
    ) -> (Option<SecretString>, SigningPanel) {
        let source = match operation {
            CredentialOperation::Gpg => "GnuPG",
            CredentialOperation::Ssh | CredentialOperation::SshSign => "SSH",
        };
        let mut state = self.prepare(Scene::Secret, source, prompt);
        state.operation = Some(operation);
        let socket = self.socket.clone();
        let output = self.output.clone();
        let (reply, rx) = mpsc::channel();
        let (cancel, canceled) = mpsc::channel();
        let worker = thread::spawn(move || {
            lease::interact(&socket, Duration::from_secs(120), response, |signals| {
                launch_panel(
                    state,
                    output,
                    signals,
                    Some(Signing {
                        reply,
                        stream,
                        canceled,
                    }),
                );
                None::<()>
            });
        });
        (rx.recv().ok(), SigningPanel { cancel, worker })
    }

    fn show(&self, scene: Scene, source: &str, prompt: Prompt) -> Option<CredentialAnswer> {
        let state = self.prepare(scene, source, prompt);
        lease::interact(
            &self.socket,
            Duration::from_secs(120),
            std::io::stdout(),
            |revoked| (self.render)(state, self.output.clone(), revoked),
        )
    }
}

enum DialogStatus {
    Pending,
    Finished(Option<CredentialAnswer>),
}

fn completion(state: &mut OverlayState, invalid: bool) -> DialogStatus {
    if invalid {
        state.event(keyveil_overlay::Event::Close);
        DialogStatus::Finished(None)
    } else if state.operation.is_some()
        && state.scene == Scene::Running
        && !state.closed
        && let Some(answer) = state.take_answer()
    {
        DialogStatus::Finished(Some(answer))
    } else if ui::finished(state) {
        DialogStatus::Finished(state.take_answer())
    } else {
        DialogStatus::Pending
    }
}

fn monitor(
    revoked: &std::sync::atomic::AtomicBool,
    stopped: &mpsc::Receiver<()>,
    mut request: impl FnMut(mpsc::Sender<DialogStatus>),
) -> Option<CredentialAnswer> {
    const POLL: Duration = Duration::from_millis(20);
    let active = || {
        !revoked.load(Ordering::Acquire)
            && matches!(stopped.try_recv(), Err(mpsc::TryRecvError::Empty))
    };
    while active() {
        let (snapshot, status) = mpsc::channel();
        request(snapshot);
        // Keep one snapshot in flight. A slow frame does not end the lease.
        loop {
            match status.recv_timeout(POLL) {
                Ok(DialogStatus::Pending) => break,
                Ok(DialogStatus::Finished(answer)) if active() => return answer,
                Err(mpsc::RecvTimeoutError::Timeout) if active() => continue,
                _ => return None,
            }
        }
        thread::sleep(POLL);
    }
    None
}

fn launch(
    state: OverlayState,
    output: keyveil_core::Overlay,
    revoked: Arc<lease::LeaseSignals>,
) -> Option<CredentialAnswer> {
    launch_panel(state, output, revoked, None)
}

fn launch_panel(
    state: OverlayState,
    output: keyveil_core::Overlay,
    revoked: Arc<lease::LeaseSignals>,
    signing: Option<Signing>,
) -> Option<CredentialAnswer> {
    run_panel(state, output, move |handle, stopped| {
        let mut pending_touch = false;
        let answer = monitor(&revoked.revoked, stopped, |snapshot| {
            if let Some(signing) = &signing {
                match status(&signing.stream) {
                    Status::Waiting => {}
                    Status::Touch => pending_touch = true,
                    Status::Stopped | Status::Signed => {
                        let _ = snapshot.send(DialogStatus::Finished(None));
                        return;
                    }
                }
            }
            if revoked.take_focus() {
                ui::focus(handle);
            }
            let flag = revoked.clone();
            handle.update_if(move |state, _| {
                let invalid = flag.revoked.load(Ordering::Acquire);
                let _ = snapshot.send(completion(state, invalid));
                invalid
            });
        });
        if let Some(signing) = signing {
            handle.release_keys();
            if let Some(CredentialAnswer::Secret(pin)) = answer
                && revoked.continue_notification()
                && signing.reply.send(pin).is_ok()
            {
                drop(signing.reply);
                wait_for_signature(
                    handle,
                    &revoked,
                    stopped,
                    &signing.stream,
                    Some(&signing.canceled),
                    pending_touch,
                );
            }
            None
        } else {
            answer
        }
    })
}

fn run_panel(
    state: OverlayState,
    output: keyveil_core::Overlay,
    monitor_panel: impl FnOnce(&ui::Panel, &mpsc::Receiver<()>) -> Option<CredentialAnswer>
    + Send
    + 'static,
) -> Option<CredentialAnswer> {
    let (worker, started) = mpsc::channel();
    let (shutdown, stopped) = mpsc::channel::<()>();
    let result = ui::launch(state, output, move |handle, app| {
        let worker_thread = thread::spawn(move || {
            let answer = monitor_panel(&handle, &stopped);
            handle.close();
            app.quit();
            answer
        });
        let _ = worker.send(worker_thread);
    });
    drop(shutdown);
    let answer = started.try_recv().ok()?.join().ok()?;
    result.ok()?;
    answer
}

fn wait_for_signature(
    handle: &ui::Panel,
    signals: &lease::LeaseSignals,
    stopped: &mpsc::Receiver<()>,
    stream: &UnixStream,
    canceled: Option<&mpsc::Receiver<()>>,
    mut pending_touch: bool,
) {
    // A fast signature should still show Running without delaying the caller.
    let start = std::time::Instant::now();
    let mut signed = false;
    monitor(&signals.revoked, stopped, |snapshot| {
        let mut touch = std::mem::take(&mut pending_touch);
        if !signed {
            match status(stream) {
                Status::Waiting => {}
                Status::Touch => touch = true,
                Status::Signed => signed = true,
                Status::Stopped => {
                    let _ = snapshot.send(DialogStatus::Finished(None));
                    return;
                }
            }
        }
        if canceled.is_some_and(|rx| rx.try_recv().is_ok()) {
            let _ = snapshot.send(DialogStatus::Finished(None));
            return;
        }
        let ready = signed && start.elapsed() >= Duration::from_millis(300);
        handle.update_if(move |state, _| {
            if touch {
                state.wait_for_signing_touch();
            }
            let show =
                ready && matches!(state.scene, Scene::Running | Scene::Touch) && !state.closed;
            if show {
                state.finish_operation();
            }
            let _ = snapshot.send(completion(state, false));
            show || touch
        });
    });
}

impl RuneUi {
    fn agent_dialog(
        &self,
        scene: Scene,
        source: &str,
        prompt: Prompt,
        cancelled: impl Fn() -> bool + Send,
    ) -> Option<CredentialAnswer> {
        let state = self.prepare(scene, source, prompt);
        lease::agent(&self.socket, cancelled, |signals| {
            (self.render)(state, self.output.clone(), signals)
        })
    }

    /// The caller checks request validity until the display lease is returned.
    pub fn agent_input(
        &self,
        source: &str,
        prompt: &str,
        cancelled: impl Fn() -> bool + Send,
    ) -> Option<SecretString> {
        self.agent_pin(source, askpass_prompt(prompt), cancelled)
    }

    /// Use only the attempt status reported for this request.
    pub fn agent_pin(
        &self,
        source: &str,
        prompt: Prompt,
        cancelled: impl Fn() -> bool + Send,
    ) -> Option<SecretString> {
        let blocked = matches!(prompt.attempts, Attempts::Last | Attempts::Locked);
        let scene = if blocked { Scene::Error } else { Scene::Secret };
        match self.agent_dialog(scene, source, prompt, cancelled)? {
            CredentialAnswer::Secret(value) if !blocked => Some(value),
            _ => None,
        }
    }

    pub fn password_input(
        &self,
        source: &str,
        prompt: &str,
        feedback: PasswordFeedback,
        cancelled: impl Fn() -> bool + Send,
    ) -> Option<PasswordAnswer> {
        let mut state = self.prepare(Scene::Secret, source, askpass_prompt(prompt));
        state.password_feedback = feedback;
        state.report_password_cancellation = true;
        state
            .secret
            .set_revealed(feedback == PasswordFeedback::Echo);
        match lease::agent(&self.socket, cancelled, |signals| {
            (self.render)(state, self.output.clone(), signals)
        })? {
            CredentialAnswer::Secret(value) => Some(PasswordAnswer::Secret(value)),
            CredentialAnswer::Cancelled => Some(PasswordAnswer::Cancelled),
            _ => None,
        }
    }

    pub fn agent_confirm(
        &self,
        source: &str,
        prompt: &str,
        cancelled: impl Fn() -> bool + Send,
    ) -> bool {
        matches!(
            self.agent_dialog(Scene::Confirm, source, askpass_prompt(prompt), cancelled),
            Some(CredentialAnswer::Confirmed)
        )
    }

    pub fn askpass_input(&self, source: askpass::Source, prompt: &str) -> Option<SecretString> {
        let label = match source {
            askpass::Source::Git => "Git",
            askpass::Source::Sudo => "sudo",
            askpass::Source::Ssh => "SSH",
        };
        match self.show(Scene::Secret, label, askpass_prompt(prompt))? {
            CredentialAnswer::Secret(value) => Some(value),
            _ => None,
        }
    }
}

impl askpass::Ui for RuneUi {
    fn input(&mut self, prompt: &str) -> Option<SecretString> {
        self.askpass_input(askpass::Source::Ssh, prompt)
    }
    fn confirm(&mut self, prompt: &str) -> bool {
        matches!(
            self.show(Scene::Confirm, "SSH", askpass_prompt(prompt)),
            Some(CredentialAnswer::Confirmed)
        )
    }
    fn notify(&mut self, prompt: &str) {
        self.ssh_notification(prompt, || false);
    }
}
fn askpass_prompt(prompt: &str) -> Prompt {
    Prompt {
        description: prompt.into(),
        ..Default::default()
    }
}

impl pinentry::Ui for RuneUi {
    fn input(&mut self, prompt: Prompt) -> Option<SecretString> {
        match self.show(Scene::Secret, "GnuPG", prompt)? {
            CredentialAnswer::Secret(value) => Some(value),
            _ => None,
        }
    }
    fn confirm(&mut self, prompt: Prompt) -> bool {
        matches!(
            self.show(Scene::Confirm, "GnuPG", prompt),
            Some(CredentialAnswer::Confirmed)
        )
    }
    fn blocked(&mut self, prompt: Prompt) {
        self.show(Scene::Error, "GnuPG", prompt);
    }
}
