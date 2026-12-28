//! Assuan stays on the agent's original pipes. Each dialog must be separately
//! authorized by the GPG worker that observed PINENTRY_LAUNCHED.
mod caller;
use keyveil_credentials::{
    managed::{
        Role,
        dialog::{self, Answer, Dialog, Receipt},
    },
    memory,
    pinentry::{self, Prompt, Ui},
};
use rune_edit::SecretString;
use std::{io, process::ExitCode};

struct Session {
    caller: Option<caller::Caller>,
    pending: Option<Receipt>,
}

impl Session {
    fn dialog(&mut self, request: Dialog) -> Option<Answer> {
        self.pending.take();
        let caller = self.caller.as_ref()?;
        caller.validate().ok()?;
        let (answer, receipt) = dialog::request(Role::Gpg, request).ok()?;
        caller.validate().ok()?;
        self.pending = Some(receipt);
        Some(answer)
    }
}

impl Ui for Session {
    fn response_sent(&mut self) {
        if let Some(receipt) = self.pending.take() {
            receipt.sent();
        }
    }
    fn input(&mut self, prompt: Prompt) -> Option<SecretString> {
        match self.dialog(Dialog::Input(prompt))? {
            Answer::Input(pin) => Some(pin),
            _ => None,
        }
    }
    fn confirm(&mut self, prompt: Prompt) -> bool {
        matches!(self.dialog(Dialog::Confirm(prompt)), Some(Answer::Accepted))
    }
    fn message(&mut self, prompt: Prompt) -> bool {
        let ok = matches!(self.dialog(Dialog::Message(prompt)), Some(Answer::Accepted));
        if ok {
            self.response_sent();
        }
        ok
    }
    fn blocked(&mut self, prompt: Prompt) {
        let _ = self.dialog(Dialog::Blocked(prompt));
        self.response_sent();
    }
}

fn main() -> ExitCode {
    if memory::protect().is_err() {
        return ExitCode::FAILURE;
    }
    let caller = Role::Gpg
        .require_owner()
        .and_then(|()| caller::Caller::capture(caller::Source::Pinentry))
        .ok();
    let mut session = Session {
        caller,
        pending: None,
    };
    let Ok(mut out) = memory::response_file() else {
        return ExitCode::FAILURE;
    };
    match pinentry::run(io::stdin().lock(), &mut out, &mut session, || None) {
        Ok(()) => ExitCode::SUCCESS,
        Err(_) => ExitCode::FAILURE,
    }
}
