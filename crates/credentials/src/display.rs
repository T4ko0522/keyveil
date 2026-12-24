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
    /// Display an OpenSSH notification until its caller cancels it.
    pub fn ssh_notification(&self, prompt: &str, cancelled: impl Fn() -> bool + Send) {
        let touch = askpass::touch_requested(prompt);
        let scene = if touch { Scene::Touch } else { Scene::Running };
        let mut state = self.prepare(scene, "SSH", Prompt::default());
        if touch {
            state.heading = Some(if state.japanese {
                "SSH · キーにタッチ".into()
            } else {
                "SSH · Touch your security key".into()
            });
        } else {
            state.heading = Some(if state.japanese {
                "SSH · 通知".into()
            } else {
                "SSH · Notification".into()
            });
            state.details = prompt.into();
        }
        lease::notice(&self.socket, touch, cancelled, |signals| {
            (self.render)(state, self.output.clone(), signals);
        });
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
    pub fn signature_created(&self) {
        let state = OverlayState::signature_created(self.theme.clone(), japanese());
        lease::notify(&self.socket, |revoked| {
            (self.render)(state, self.output.clone(), revoked);
        });
    }

    pub fn ssh_connected(&self) {
        let mut state = OverlayState::new(Scene::Success);
        state.theme = self.theme.clone();
        state.japanese = japanese();
        state.operation = Some(CredentialOperation::Ssh);
        state.finish_operation();
        lease::notify(&self.socket, |revoked| {
            (self.render)(state, self.output.clone(), revoked);
        });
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
            CredentialOperation::Ssh => "SSH",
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
    let (worker, started) = mpsc::channel();
    let (shutdown, stopped) = mpsc::channel::<()>();
    let result = ui::launch(state, output, move |handle, app| {
        let worker_thread = thread::spawn(move || {
            let answer = monitor(&revoked.revoked, &stopped, |snapshot| {
                if signing
                    .as_ref()
                    .is_some_and(|s| status(&s.stream) != Status::Waiting)
                {
                    let _ = snapshot.send(DialogStatus::Finished(None));
                    return;
                }
                if revoked.take_focus() {
                    ui::focus(&handle);
                }
                let flag = revoked.clone();
                handle.update_if(move |state, _| {
                    let invalid = flag.revoked.load(Ordering::Acquire);
                    let _ = snapshot.send(completion(state, invalid));
                    invalid
                });
            });
            let answer = if let Some(signing) = signing {
                handle.release_keys();
                if let Some(CredentialAnswer::Secret(pin)) = answer
                    && revoked.continue_notification()
                    && signing.reply.send(pin).is_ok()
                {
                    drop(signing.reply);
                    wait_for_signature(
                        &handle,
                        &revoked,
                        &stopped,
                        &signing.stream,
                        &signing.canceled,
                    );
                }
                None
            } else {
                answer
            };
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
    canceled: &mpsc::Receiver<()>,
) {
    // A fast signature should still show Running without delaying the caller.
    let start = std::time::Instant::now();
    let mut signed = false;
    monitor(&signals.revoked, stopped, |snapshot| {
        if !signed {
            match status(stream) {
                Status::Waiting => {}
                Status::Signed => signed = true,
                Status::Stopped => {
                    let _ = snapshot.send(DialogStatus::Finished(None));
                    return;
                }
            }
        }
        if canceled.try_recv().is_ok() {
            let _ = snapshot.send(DialogStatus::Finished(None));
            return;
        }
        let ready = signed && start.elapsed() >= Duration::from_millis(300);
        handle.update_if(move |state, _| {
            let show = ready && state.scene == Scene::Running && !state.closed;
            if show {
                state.finish_operation();
            }
            let _ = snapshot.send(completion(state, false));
            show
        });
    });
}

impl RuneUi {
    fn agent_dialog(
        &self,
        scene: Scene,
        source: &str,
        prompt: &str,
        cancelled: impl Fn() -> bool + Send,
    ) -> Option<CredentialAnswer> {
        let state = self.prepare(scene, source, askpass_prompt(prompt));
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
        match self.agent_dialog(Scene::Secret, source, prompt, cancelled)? {
            CredentialAnswer::Secret(value) => Some(value),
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
            self.agent_dialog(Scene::Confirm, source, prompt, cancelled),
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
