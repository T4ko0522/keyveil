use keyveil_credentials::askpass::{self, Ui};
use rune_edit::{SecretInput, SecretString};

struct Dialog;
impl Ui for Dialog {
    fn input(&mut self, prompt: &str) -> Option<SecretString> {
        assert_eq!(prompt, "SSH passphrase");
        Some(SecretInput::new("dummy").take_secret())
    }
    fn confirm(&mut self, _: &str) -> bool {
        panic!("unexpected confirmation")
    }
    fn notify(&mut self, _: &str) {
        panic!("unexpected notification")
    }
}

#[test]
fn sends_input_to_the_supplied_output() {
    let mut output = Vec::new();
    askpass::run(None, "SSH passphrase", &mut Dialog, &mut output).unwrap();
    assert_eq!(output, b"dummy\n");
}

struct Confirmation(bool);
impl Ui for Confirmation {
    fn input(&mut self, _: &str) -> Option<SecretString> {
        panic!("unexpected input")
    }
    fn confirm(&mut self, prompt: &str) -> bool {
        assert_eq!(prompt, "Allow agent use?");
        self.0
    }
    fn notify(&mut self, _: &str) {
        panic!("unexpected notification")
    }
}

#[test]
fn confirmation_returns_only_a_status() {
    for accepted in [true, false] {
        let mut output = Vec::new();
        let result = askpass::run(
            Some("confirm"),
            "Allow agent use?",
            &mut Confirmation(accepted),
            &mut output,
        );
        assert_eq!(result.is_ok(), accepted);
        assert!(output.is_empty());
    }
}

struct Notification(bool);
impl Ui for Notification {
    fn input(&mut self, _: &str) -> Option<SecretString> {
        panic!("unexpected input")
    }
    fn confirm(&mut self, _: &str) -> bool {
        panic!("unexpected confirmation")
    }
    fn notify(&mut self, prompt: &str) {
        assert_eq!(prompt, "Touch key");
        self.0 = true;
    }
}

#[test]
fn notification_has_no_response_data() {
    let mut ui = Notification(false);
    let mut output = Vec::new();
    askpass::run(Some("none"), "Touch key", &mut ui, &mut output).unwrap();
    assert!(ui.0);
    assert!(output.is_empty());
}

#[test]
fn unknown_mode_does_not_open_a_dialog() {
    let mut output = Vec::new();
    assert!(matches!(
        askpass::run(Some("unknown"), "", &mut Dialog, &mut output),
        Err(askpass::Error::UnsupportedMode)
    ));
    assert!(output.is_empty());
}

struct Input(Option<SecretString>);
impl Ui for Input {
    fn input(&mut self, _: &str) -> Option<SecretString> {
        self.0.take()
    }
    fn confirm(&mut self, _: &str) -> bool {
        panic!("unexpected confirmation")
    }
    fn notify(&mut self, _: &str) {
        panic!("unexpected notification")
    }
}

#[test]
fn input_cannot_be_reused_by_another_invocation() {
    let mut ui = Input(Some(SecretInput::new("dummy").take_secret()));
    let mut output = Vec::new();
    askpass::run(None, "", &mut ui, &mut output).unwrap();
    assert!(matches!(
        askpass::run(None, "", &mut ui, &mut output),
        Err(askpass::Error::Cancelled)
    ));
    assert_eq!(output, b"dummy\n");
}

#[test]
fn cancellation_does_not_write() {
    let mut output = Vec::new();
    assert!(matches!(
        askpass::run(None, "", &mut Input(None), &mut output),
        Err(askpass::Error::Cancelled)
    ));
    assert!(output.is_empty());
}

#[test]
fn output_failure_consumes_the_response() {
    struct FailedOutput;
    impl std::io::Write for FailedOutput {
        fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut ui = Input(Some(SecretInput::new("dummy").take_secret()));
    assert!(matches!(
        askpass::run(None, "", &mut ui, &mut FailedOutput),
        Err(askpass::Error::Output(_))
    ));
    assert!(matches!(
        askpass::run(None, "", &mut ui, &mut Vec::new()),
        Err(askpass::Error::Cancelled)
    ));
}

#[test]
fn empty_input_is_a_valid_response() {
    let mut output = Vec::new();
    askpass::run(
        None,
        "",
        &mut Input(Some(SecretString::default())),
        &mut output,
    )
    .unwrap();
    assert_eq!(output, b"\n");
}

#[test]
fn rejects_embedded_line_terminators_before_writing() {
    for value in ["a\nb", "a\rb", "a\0b"] {
        let mut output = vec![];
        let mut ui = Input(Some(value.into()));
        assert!(matches!(
            askpass::run(None, "", &mut ui, &mut output),
            Err(askpass::Error::InvalidInput)
        ));
        assert!(output.is_empty());
    }
}

#[test]
fn only_openssh_user_presence_notifications_are_touch_requests() {
    for prompt in [
        "Confirm user presence for key ED25519-SK SHA256:dummy",
        "Confirm user presence for key ECDSA384-SK MD5:dummy",
        "Confirm user presence for key ECDSA-SK SHA256:dummy\npublic key authentication request",
    ] {
        assert!(askpass::touch_requested(prompt));
    }
    for prompt in [
        "Touch key",
        "User presence confirmed",
        "Confirm user presence for key ",
        "Confirm user presence for key RSA SHA256:dummy",
    ] {
        assert!(!askpass::touch_requested(prompt));
    }
}
