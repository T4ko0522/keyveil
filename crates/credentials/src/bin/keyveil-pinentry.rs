mod caller;

use keyveil_credentials::{
    display::{RuneUi, SigningPanel},
    pinentry::{self, Prompt, Ui},
    signing::Listener,
};
use rune_edit::SecretString;
use std::{io, os::unix::net::UnixStream, process::ExitCode, sync::Arc};

struct Session {
    ui: RuneUi,
    caller: Option<caller::Caller>,
    listener: Option<Listener>,
    stream: Option<Arc<UnixStream>>,
    panel: Option<SigningPanel>,
}

impl Session {
    fn reset(&mut self) {
        self.listener = None;
        if let Some(panel) = self.panel.take() {
            panel.cancel();
        }
    }
}
impl Ui for Session {
    fn response_sent(&mut self) {
        if self.panel.is_none() {
            self.ui.response_sent();
        }
    }
    fn input(&mut self, prompt: Prompt) -> Option<SecretString> {
        self.caller.as_ref()?.validate().ok()?;
        if let Some(stream) = self.listener.take().and_then(Listener::accept) {
            // gpg-agent waits for its direct child to exit before signing. The child
            // inherits the Assuan pipes and owns the panel through SIG_CREATED.
            // SAFETY: only the first dialog can take the listener, before Rune or
            // any worker threads start. The parent exits without flushing shared IO.
            unsafe {
                match libc::fork() {
                    -1 => return None,
                    0 => {
                        libc::setsid();
                    }
                    _ => libc::_exit(0),
                }
            }
            self.stream = Some(Arc::new(stream));
        }
        self.reset();
        let Some(stream) = &self.stream else {
            let pin = self.ui.input(prompt);
            self.caller.as_ref()?.validate().ok()?;
            return pin;
        };
        let (pin, panel) = self.ui.signing_input(prompt, stream.clone());
        self.panel = Some(panel);
        self.caller.as_ref()?.validate().ok()?;
        pin
    }
    fn message(&mut self, prompt: Prompt) -> bool {
        if self
            .caller
            .as_ref()
            .is_none_or(|caller| caller.validate().is_err())
        {
            return false;
        }
        self.reset();
        self.ui.message(prompt)
    }
    fn confirm(&mut self, prompt: Prompt) -> bool {
        if self
            .caller
            .as_ref()
            .is_none_or(|caller| caller.validate().is_err())
        {
            return false;
        }
        self.reset();
        self.ui.confirm(prompt)
    }
    fn blocked(&mut self, prompt: Prompt) {
        if self
            .caller
            .as_ref()
            .is_none_or(|caller| caller.validate().is_err())
        {
            return;
        }
        self.reset();
        self.ui.blocked(prompt);
    }
}

fn main() -> ExitCode {
    if keyveil_credentials::memory::protect().is_err() {
        return ExitCode::FAILURE;
    }
    let Ok(ui) = RuneUi::load() else {
        return ExitCode::FAILURE;
    };
    let mut session = Session {
        ui,
        caller: caller::Caller::capture(caller::Source::Pinentry).ok(),
        listener: Listener::bind().ok(),
        stream: None,
        panel: None,
    };
    let Ok(mut response) = keyveil_credentials::memory::response_file() else {
        return ExitCode::FAILURE;
    };
    let result = pinentry::run(io::stdin().lock(), &mut response, &mut session, || None);
    if let Some(panel) = session.panel {
        panel.wait();
    }
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
