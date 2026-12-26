//! Request-local dialogs. The daemon only sees the display lease.
pub mod keyring;
mod lease;
pub mod polkit;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod timing;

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
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};

pub use keyveil_overlay::PasswordFeedback;

#[derive(Debug)]
pub enum PasswordAnswer {
    Secret(SecretString),
    Cancelled,
}

type Render = fn(
    OverlayState,
    keyveil_core::Overlay,
    Arc<lease::LeaseSignals>,
    Option<Delivery>,
) -> Option<CredentialAnswer>;

struct Delivery {
    source: String,
    answer: mpsc::Sender<CredentialAnswer>,
    sent: mpsc::Receiver<()>,
}

struct Receipt {
    sent: mpsc::Sender<()>,
    worker: thread::JoinHandle<()>,
}

impl Receipt {
    fn finish(self, delivered: bool) {
        if delivered {
            let _ = self.sent.send(());
        }
        drop(self.sent);
        let _ = self.worker.join();
    }
}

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
    pending: Mutex<Option<Receipt>>,
}

impl Drop for RuneUi {
    fn drop(&mut self) {
        // Take poisoned data solely to discard the pending answer and stop
        // its worker. Never acknowledge or reuse a partially updated receipt.
        let pending = match self.pending.get_mut() {
            Ok(pending) => pending,
            Err(poisoned) => poisoned.into_inner(),
        };
        if let Some(receipt) = pending.take() {
            receipt.finish(false);
        }
    }
}

impl RuneUi {
    fn lock_pending(&self) -> Option<std::sync::MutexGuard<'_, Option<Receipt>>> {
        match self.pending.lock() {
            Ok(pending) => Some(pending),
            Err(poisoned) => {
                if let Some(receipt) = poisoned.into_inner().take() {
                    receipt.finish(false);
                }
                None
            }
        }
    }

    /// Only the caller that actually sent the answer may acknowledge it.
    pub fn response_sent(&self) {
        if let Some(mut pending) = self.lock_pending()
            && let Some(receipt) = pending.take()
        {
            receipt.finish(true);
        }
    }

    fn prompt(
        &self,
        mut state: OverlayState,
        source: &str,
        cancelled: impl Fn() -> bool,
    ) -> Option<CredentialAnswer> {
        let mut pending = self.lock_pending()?;
        if let Some(previous) = pending.take() {
            previous.finish(false);
        }
        if cancelled() {
            return None;
        }
        state.await_delivery = true;
        let (answer, replies) = mpsc::channel();
        let (sent, delivered) = mpsc::channel();
        let delivery = Delivery {
            source: source.into(),
            answer: answer.clone(),
            sent: delivered,
        };
        let socket = self.socket.clone();
        let render = self.render;
        let output = self.output.clone();
        let withdrawn = Arc::new(AtomicBool::new(false));
        let stop = withdrawn.clone();
        let worker = thread::spawn(move || {
            let result = lease::agent(
                &socket,
                || stop.load(Ordering::Acquire),
                |signals| render(state, output, signals, Some(delivery)),
            );
            // Explicit cancellation (systemd) is returned only after lease validation.
            if let Some(value) = result {
                let _ = answer.send(value);
            }
        });
        let receipt = Receipt { sent, worker };
        // The request validity check may borrow the caller's socket or session.
        loop {
            let reply = replies.recv_timeout(Duration::from_millis(15));
            if cancelled() {
                withdrawn.store(true, Ordering::Release);
                receipt.finish(false);
                return None;
            }
            match reply {
                Ok(answer) => {
                    *pending = Some(receipt);
                    return Some(answer);
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    receipt.finish(false);
                    return None;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => (),
            }
        }
    }

    /// Display a touch explicitly requested by the calling integration.
    pub fn touch_notification(&self, source: &str, cancelled: impl Fn() -> bool + Send) {
        let mut state = self.prepare(Scene::Touch, source, Prompt::default());
        state.heading = Some(if state.japanese {
            format!("{source} · キーにタッチ")
        } else {
            format!("{source} · Touch your security key")
        });
        lease::notice(&self.socket, true, cancelled, |signals| {
            (self.render)(state, self.output.clone(), signals, None);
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
                (self.render)(state, self.output.clone(), signals, None);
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
            pending: Mutex::default(),
        }
    }

    pub fn operation_completed(&self, operation: CredentialOperation) {
        let state = OverlayState::completed_operation(operation, self.theme.clone(), japanese());
        lease::notify(&self.socket, |revoked| {
            (self.render)(state, self.output.clone(), revoked, None);
        });
    }

    pub fn signing_touch(&self, operation: CredentialOperation, stream: UnixStream) {
        let mut state = OverlayState::new(Scene::Running);
        state.theme = self.theme.clone();
        state.japanese = japanese();
        state.operation = Some(operation);
        state.wait_for_touch();
        self.watch_touch(state, stream, None);
    }

    pub fn card_touch(&self, source: &str, stream: UnixStream) {
        let mut state = self.prepare(Scene::Touch, source, Prompt::default());
        state.heading = Some(format!("{source} · {}", state.label()));
        self.watch_touch(state, stream, Some(source.to_owned()));
    }

    fn watch_touch(&self, mut state: OverlayState, stream: UnixStream, card: Option<String>) {
        // Hand the channel from the queue monitor to the panel exactly once.
        let replay = matches!(
            state.operation,
            Some(CredentialOperation::Gpg | CredentialOperation::SshSign)
        );
        let queued = std::sync::Mutex::new(Some((stream, None::<std::time::Instant>)));
        lease::notice(
            &self.socket,
            true,
            || {
                let Ok(mut pending) = queued.lock() else {
                    return true;
                };
                let Some((stream, completed)) = pending.as_mut() else {
                    return false;
                };
                if let Some(at) = completed {
                    return at.elapsed() >= Duration::from_secs(5);
                }
                // The touch hint and completion can both arrive before the grant.
                loop {
                    match status(stream) {
                        Status::Waiting => return false,
                        Status::Touch => continue,
                        Status::Completed if replay => {
                            *completed = Some(std::time::Instant::now());
                            return false;
                        }
                        Status::Stopped | Status::Completed => return true,
                    }
                }
            },
            |signals| {
                let Ok(mut pending) = queued.lock() else {
                    return;
                };
                let Some((stream, completed)) = pending.take() else {
                    return;
                };
                drop(pending);
                if completed.is_some() {
                    state.finish_operation();
                    (self.render)(state, self.output.clone(), signals, None);
                } else {
                    run_panel(state, self.output.clone(), move |handle, stopped| {
                        wait_for_operation(
                            handle,
                            &signals,
                            stopped,
                            &stream,
                            None,
                            false,
                            card.as_deref(),
                        );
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
            state.repeat_label = prompt.repeat;
            state.repeat_error = prompt.repeat_error;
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
        prefetch_pinentry();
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
            CredentialOperation::Age => "age",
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
                    None,
                );
                None::<()>
            });
        });
        (rx.recv().ok(), SigningPanel { cancel, worker })
    }

    fn show(&self, scene: Scene, source: &str, prompt: Prompt) -> Option<CredentialAnswer> {
        let state = self.prepare(scene, source, prompt);
        self.prompt(state, source, || lease::fd_disconnected(&std::io::stdout()))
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
    } else if (state.operation.is_some() || state.await_delivery)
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
    delivery: Option<Delivery>,
) -> Option<CredentialAnswer> {
    launch_panel(state, output, revoked, None, delivery)
}

fn launch_panel(
    state: OverlayState,
    output: keyveil_core::Overlay,
    revoked: Arc<lease::LeaseSignals>,
    signing: Option<Signing>,
    delivery: Option<Delivery>,
) -> Option<CredentialAnswer> {
    run_panel(state, output, move |handle, stopped| {
        let mut pending_touch = false;
        let answer = monitor(&revoked.revoked, stopped, |snapshot| {
            if let Some(signing) = &signing {
                match status(&signing.stream) {
                    Status::Waiting => {}
                    Status::Touch => pending_touch = true,
                    Status::Stopped | Status::Completed => {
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
        if let Some(delivery) = delivery
            && let Some(answer @ (CredentialAnswer::Secret(_) | CredentialAnswer::Confirmed)) =
                answer
        {
            handle.release_keys();
            if revoked.continue_notification() && delivery.answer.send(answer).is_ok() {
                let mut sent = false;
                monitor(&revoked.revoked, stopped, |snapshot| {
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
        } else if let Some(signing) = signing {
            handle.release_keys();
            if let Some(CredentialAnswer::Secret(pin)) = answer
                && revoked.continue_notification()
                && signing.reply.send(pin).is_ok()
            {
                drop(signing.reply);
                wait_for_operation(
                    handle,
                    &revoked,
                    stopped,
                    &signing.stream,
                    Some(&signing.canceled),
                    pending_touch,
                    None,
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

fn wait_for_operation(
    handle: &ui::Panel,
    signals: &lease::LeaseSignals,
    stopped: &mpsc::Receiver<()>,
    stream: &UnixStream,
    canceled: Option<&mpsc::Receiver<()>>,
    mut pending_touch: bool,
    card: Option<&str>,
) {
    // A fast signature should still show Running without delaying the caller.
    let start = std::time::Instant::now();
    let mut completed = false;
    let mut card = card.map(str::to_owned);
    monitor(&signals.revoked, stopped, |snapshot| {
        let mut touch = std::mem::take(&mut pending_touch);
        if !completed {
            match status(stream) {
                Status::Waiting => {}
                Status::Touch => touch = true,
                Status::Completed => completed = true,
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
        let ready = completed && start.elapsed() >= Duration::from_millis(300);
        let source = if ready { card.take() } else { None };
        handle.update_if(move |state, _| {
            if touch {
                state.wait_for_touch();
            }
            let show =
                ready && matches!(state.scene, Scene::Running | Scene::Touch) && !state.closed;
            if show {
                if let Some(source) = source {
                    state.acknowledge(&source);
                } else {
                    state.finish_operation();
                }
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
        self.prompt(state, source, cancelled)
    }

    /// Check request validity until the answer is handed to the caller.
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
        match self.prompt(state, source, cancelled)? {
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
    fn response_sent(&mut self) {
        RuneUi::response_sent(self);
    }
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

// On a cold start, fetching the UI code one page fault at a time can stall
// the first frame under I/O pressure. Only hint on the first actual GETPIN,
// before requesting a display lease. Never read credentials or start a UI here.
fn prefetch_pinentry() {
    use rustix::fs::{Advice, fadvise};
    use std::{fs::File, num::NonZeroU64, sync::Once};

    static FIRST: Once = Once::new();
    FIRST.call_once(|| {
        let Ok(file) = File::open("/proc/self/exe") else {
            return;
        };
        let Ok(metadata) = file.metadata() else {
            return;
        };
        // Linux caps readahead per call. Bound the total even for binaries
        // with hundreds of MiB of unmapped debug information.
        const CHUNK: u64 = 512 * 1024;
        let end = metadata.len().min(128 * 1024 * 1024);
        for offset in (0..end).step_by(CHUNK as usize) {
            let len = NonZeroU64::new(CHUNK.min(end - offset));
            if fadvise(&file, offset, len, Advice::WillNeed).is_err() {
                break;
            }
        }
    });
}

impl pinentry::Ui for RuneUi {
    fn message(&mut self, prompt: Prompt) -> bool {
        let state = self.prepare(Scene::Information, "GnuPG", prompt);
        matches!(
            lease::interact(
                &self.socket,
                Duration::from_secs(120),
                std::io::stdout(),
                |signals| { (self.render)(state, self.output.clone(), signals, None) }
            ),
            Some(CredentialAnswer::Confirmed)
        )
    }
    fn response_sent(&mut self) {
        RuneUi::response_sent(self);
    }
    fn input(&mut self, prompt: Prompt) -> Option<SecretString> {
        prefetch_pinentry();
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
