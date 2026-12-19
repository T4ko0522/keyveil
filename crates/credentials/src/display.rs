//! Request-local dialogs. The daemon only sees the display lease.
mod lease;
#[cfg(test)]
mod tests;

use crate::{
    askpass,
    pinentry::{self, Attempts, Prompt},
};
use keyveil_core::{Theme, japanese};
use keyveil_overlay::{CredentialAnswer, OverlayState, Scene, ui};
use rune_edit::SecretString;
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::Duration,
};

type Render =
    fn(OverlayState, keyveil_core::Overlay, Arc<lease::LeaseSignals>) -> Option<CredentialAnswer>;

pub struct RuneUi {
    socket: PathBuf,
    theme: Theme,
    output: keyveil_core::Overlay,
    render: Render,
}

impl RuneUi {
    pub fn load() -> std::io::Result<Self> {
        let root = std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .ok_or(std::io::ErrorKind::NotFound)?;
        let config = keyveil_core::Config::load()?;
        Ok(Self::new(
            root.join("keyveil/daemon.sock"),
            config.theme,
            config.overlay,
        ))
    }

    pub fn new(socket: PathBuf, theme: Theme, output: keyveil_core::Overlay) -> Self {
        Self {
            socket,
            theme,
            output,
            render: launch,
        }
    }
    fn show(&self, scene: Scene, source: &str, prompt: Prompt) -> Option<CredentialAnswer> {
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
        let mut details = vec![prompt.error, prompt.description, prompt.label];
        if scene == Scene::Confirm {
            for (button, action) in [("OK", prompt.ok), ("×", prompt.cancel)] {
                if !action.is_empty() && action != button {
                    details.push(format!("{button}  {action}"));
                }
            }
        }
        state.details = details
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        lease::interact(&self.socket, Duration::from_secs(120), |revoked| {
            (self.render)(state, self.output.clone(), revoked)
        })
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
    let (worker, started) = mpsc::channel();
    let (shutdown, stopped) = mpsc::channel::<()>();
    let result = ui::launch(state, output, move |handle, app| {
        let worker_thread = thread::spawn(move || {
            let answer = monitor(&revoked.revoked, &stopped, |snapshot| {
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

impl askpass::Ui for RuneUi {
    fn input(&mut self, prompt: &str) -> Option<SecretString> {
        match self.show(Scene::Secret, "SSH", ssh(prompt))? {
            CredentialAnswer::Secret(value) => Some(value),
            _ => None,
        }
    }
    fn confirm(&mut self, prompt: &str) -> bool {
        matches!(
            self.show(Scene::Confirm, "SSH", ssh(prompt)),
            Some(CredentialAnswer::Confirmed)
        )
    }
    fn notify(&mut self, prompt: &str) {
        self.show(Scene::Touch, "SSH", ssh(prompt));
    }
}
fn ssh(prompt: &str) -> Prompt {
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
