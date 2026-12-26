use keyveil_credentials::pinentry::{Attempts, Counter, Pin, Prompt, Target, Ui, run};
use rune_edit::SecretString;

#[derive(Default)]
struct Dialog {
    answers: Vec<SecretString>,
    prompts: Vec<Prompt>,
    blocked: Vec<Attempts>,
    confirmations: Vec<String>,
    sent: usize,
    messages: Vec<String>,
    cancel_dialog: bool,
}
impl Ui for Dialog {
    fn message(&mut self, prompt: Prompt) -> bool {
        self.messages.push(prompt.description);
        !self.cancel_dialog
    }
    fn response_sent(&mut self) {
        self.sent += 1;
    }
    fn confirm(&mut self, prompt: Prompt) -> bool {
        self.confirmations.push(prompt.description);
        !self.cancel_dialog && self.confirmations.len() == 1
    }
    fn blocked(&mut self, prompt: Prompt) {
        self.blocked.push(prompt.attempts);
    }
    fn input(&mut self, prompt: Prompt) -> Option<SecretString> {
        self.prompts.push(prompt);
        self.answers.pop()
    }
}

#[test]
fn response_completion_follows_only_successful_input_or_confirmation_flush() {
    use std::io::{self, Write};
    struct Output {
        flushes: usize,
        fail_response: bool,
    }
    impl Write for Output {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            self.flushes += 1;
            if self.fail_response && self.flushes == 2 {
                Err(io::ErrorKind::BrokenPipe.into())
            } else {
                Ok(())
            }
        }
    }
    for command in ["GETPIN\n", "CONFIRM\n"] {
        for fail in [false, true] {
            let mut ui = Dialog::default();
            ui.answers.push("dummy".into());
            let mut output = Output {
                flushes: 0,
                fail_response: fail,
            };
            assert_eq!(
                run(command.as_bytes(), &mut output, &mut ui, || None).is_ok(),
                !fail
            );
            assert_eq!(ui.sent, usize::from(!fail));
        }
    }
    let mut ui = Dialog::default();
    run(
        &b"OPTION grab\nGETPIN\nCONFIRM\nCONFIRM\nBYE\n"[..],
        &mut Vec::new(),
        &mut ui,
        || None,
    )
    .unwrap();
    assert_eq!(ui.sent, 1);
}

#[test]
fn each_getpin_needs_a_new_answer() {
    let mut dialog = Dialog::default();
    dialog.answers.push("a%b\r\n".into());
    let mut out = Vec::new();
    run(
        &b"SETDESC Sign%0Afile\nSETPROMPT PIN\nGETPIN\nSETERROR retry 1\nGETPIN\nBYE\nGETPIN\n"[..],
        &mut out,
        &mut dialog,
        || None,
    )
    .unwrap();
    assert_eq!(
        out,
        b"OK ready\nOK\nOK\nD a%25b%0D%0A\nOK\nOK\nERR 83886179 canceled\nOK\n"
    );
    assert_eq!(dialog.prompts.len(), 2);
    assert_eq!(dialog.prompts[0].description, "Sign\nfile");
    assert_eq!(dialog.prompts[1].label, "PIN");
    assert_eq!(dialog.prompts[1].error, "retry 1");
}

#[test]
fn gpg_attempt_notice_is_separate_from_scrolling_text_for_one_getpin() {
    let mut dialog = Dialog::default();
    run(
        &b"SETDESC Please unlock the card%0A%0ANumber: test%0AHolder: Name%0ACounter: 42%0A%0ARemaining attempts: 2\nSETPROMPT PIN\nGETPIN\nGETPIN\n"[..],
        &mut Vec::new(),
        &mut dialog,
        || None,
    )
    .unwrap();
    assert_eq!(dialog.prompts.len(), 2);
    assert_eq!(
        dialog.prompts[0].pin_notice.as_deref(),
        Some("Remaining attempts: 2")
    );
    assert_eq!(dialog.prompts[1].pin_notice, None);
    for prompt in &dialog.prompts {
        assert_eq!(
            prompt.description,
            "Please unlock the card\n\nNumber: test\nHolder: Name\nCounter: 42"
        );
        assert_eq!(prompt.attempts, Attempts::Unknown);
    }
}

#[test]
fn japanese_admin_pin_notice_does_not_block_the_last_attempt() {
    let mut dialog = Dialog {
        answers: vec!["dummy".into()],
        ..Default::default()
    };
    let mut out = vec![];
    run(
        "SETDESC 管理者PINを入力してください%0A%0A番号: test%0A保持者: Name%0A%0A残された試行回数:%201\nSETPROMPT Admin PIN\nGETPIN\n".as_bytes(),
        &mut out,
        &mut dialog,
        || None,
    )
    .unwrap();
    assert_eq!(out, b"OK ready\nOK\nOK\nD dummy\nOK\n");
    assert_eq!(
        dialog.prompts[0].pin_notice.as_deref(),
        Some("残された試行回数: 1")
    );
    assert_eq!(dialog.prompts[0].attempts, Attempts::Unknown);
}

#[test]
fn a_message_consumes_its_own_attempt_notice_even_if_cancelled() {
    for cancel_dialog in [false, true] {
        let mut dialog = Dialog {
            cancel_dialog,
            ..Default::default()
        };
        run(
            &b"SETDESC Card%0A%0ARemaining attempts: 2\nMESSAGE\nGETPIN\n"[..],
            &mut Vec::new(),
            &mut dialog,
            || None,
        )
        .unwrap();
        assert_eq!(dialog.messages, ["Card\n\nRemaining attempts: 2"]);
        assert_eq!(dialog.prompts[0].pin_notice, None);
        assert_eq!(dialog.prompts[0].description, "Card");
    }
}

#[test]
fn only_the_current_description_can_supply_a_pin_notice() {
    let mut dialog = Dialog::default();
    run(
        &b"SETDESC Confirm?%0A%0ARemaining attempts: 1\nCONFIRM\nGETPIN\n\
           SETDESC Remaining attempts: 2\nRESET\nGETPIN\n\
           SETDESC Counter: 2\nSETERROR Wrong PIN (try 2 of 3)\nGETPIN\n\
           SETDESC Remaining attempts: 1 of 3\nGETPIN\n\
           SETDESC Remaining attempts: 00000000000000000001\nGETPIN\n"[..],
        &mut Vec::new(),
        &mut dialog,
        || None,
    )
    .unwrap();
    assert_eq!(dialog.confirmations, ["Confirm?\n\nRemaining attempts: 1"]);
    assert_eq!(dialog.prompts.len(), 5);
    assert!(dialog.prompts.iter().all(|p| p.pin_notice.is_none()));
    assert_eq!(dialog.prompts[2].description, "Counter: 2");
    assert_eq!(dialog.prompts[3].description, "Remaining attempts: 1 of 3");
}

#[test]
fn card_metadata_and_retry_text_do_not_supply_a_verified_counter() {
    let mut dialog = Dialog::default();
    let mut out = Vec::new();
    run(
        &b"SETKEYINFO n/card-A\nSETDESC Serial%20number:%20card-A%0ARemaining%20attempts:%201\nSETPROMPT Admin%20PIN\nSETERROR PIN%20blocked%20(0%20attempts)\nGETPIN\nRESET\nSETDESC Remaining%20attempts:%202\nGETPIN\n"[..],
        &mut out,
        &mut dialog,
        || None,
    )
    .unwrap();
    assert_eq!(dialog.prompts.len(), 2);
    assert!(
        dialog
            .prompts
            .iter()
            .all(|p| p.attempts == Attempts::Unknown)
    );
    assert!(dialog.blocked.is_empty());
    assert!(!out.windows(2).any(|line| line == b"D "));
}

#[test]
fn stop_before_input_and_never_carry_a_count_to_the_next_getpin() {
    let mut dialog = Dialog {
        answers: vec!["second".into(), "first".into()],
        ..Default::default()
    };
    let mut out = vec![];
    let target = Target {
        request: 42,
        key: "A",
        pin: Pin::OpenPgpUser,
    };
    let mut counts = [2, 1, 0].into_iter();
    run(
        &b"GETPIN\nGETPIN\nGETPIN\nGETPIN\n"[..],
        &mut out,
        &mut dialog,
        || {
            Some((
                target,
                Counter {
                    target,
                    fresh: true,
                    remaining: counts.next()?,
                },
            ))
        },
    )
    .unwrap();
    assert_eq!(dialog.blocked, [Attempts::Last, Attempts::Locked]);
    assert_eq!(dialog.prompts[0].attempts, Attempts::Warning);
    assert_eq!(dialog.prompts[1].attempts, Attempts::Unknown);
    assert_eq!(
        out,
        b"OK ready\nD first\nOK\nERR 83886179 canceled\nERR 83886179 canceled\nD second\nOK\n"
    );
}

#[test]
fn unverified_counts_are_unknown() {
    let target = Target {
        request: 42,
        key: "A",
        pin: Pin::OpenPgpUser,
    };
    for (other, fresh) in [
        (
            Target {
                request: 43,
                ..target
            },
            true,
        ),
        (Target { key: "B", ..target }, true),
        (
            Target {
                pin: Pin::OpenPgpAdmin,
                ..target
            },
            true,
        ),
        (
            Target {
                pin: Pin::Fido2,
                ..target
            },
            true,
        ),
        (target, false),
    ] {
        let mut dialog = Dialog::default();
        run(
            &b"SETERROR retry 1\nGETPIN\n"[..],
            &mut Vec::new(),
            &mut dialog,
            || {
                Some((
                    target,
                    Counter {
                        target: other,
                        fresh,
                        remaining: 1,
                    },
                ))
            },
        )
        .unwrap();
        assert_eq!(dialog.prompts[0].attempts, Attempts::Unknown);
    }
}

#[test]
fn confirmation_does_not_ask_for_a_secret_and_reset_clears_context() {
    let mut dialog = Dialog::default();
    let mut out = vec![];
    run(
        &b"SETDESC Confirm%3F\nSETOK Proceed\nSETCANCEL Stop\nCONFIRM --focus=ok\nRESET\nCONFIRM\nBYE\n"[..],
        &mut out,
        &mut dialog,
        || panic!(),
    )
    .unwrap();
    assert_eq!(
        out,
        b"OK ready\nOK\nOK\nOK\nOK\nOK\nERR 83886179 canceled\nOK\n"
    );
    assert!(dialog.prompts.is_empty());
    assert_eq!(dialog.confirmations, ["Confirm?", ""]);
}

#[test]
fn incomplete_or_malformed_commands_never_open_input() {
    for input in ["GETPIN", "SETDESC bad%0Z\nGETPIN\n", &"x".repeat(1000)] {
        let mut dialog = Dialog::default();
        let mut out = vec![];
        assert!(run(input.as_bytes(), &mut out, &mut dialog, || None).is_err());
        assert_eq!(out, b"OK ready\n");
        assert!(dialog.prompts.is_empty());
    }
}

#[test]
fn broken_output_ends_the_conversation() {
    let mut dialog = Dialog::default();
    dialog.answers.push("dummy".into());
    let mut buffer = [0; 13];
    let result = run(
        &b"GETPIN\nGETPIN\n"[..],
        &mut &mut buffer[..],
        &mut dialog,
        || None,
    );
    assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::WriteZero);
    assert_eq!(dialog.prompts.len(), 1);
}

#[test]
fn escaped_bytes_are_not_split_across_data_lines() {
    let mut dialog = Dialog::default();
    dialog.answers.push(format!("{}%", "a".repeat(995)).into());
    let mut out = vec![];
    run(&b"GETPIN\n"[..], &mut out, &mut dialog, || None).unwrap();
    assert_eq!(
        out,
        format!("OK ready\nD {}\nD %25\nOK\n", "a".repeat(995)).as_bytes()
    );
}

#[test]
fn repeat_status_precedes_data_only_once_and_message_never_prompts() {
    let mut ui = Dialog::default();
    ui.answers.push("second".into());
    ui.answers.push("first".into());
    let mut out = Vec::new();
    run(
        &b"SETREPEATERROR Wrong%20value\nSETREPEAT Again\nGETPIN\nGETPIN\nMESSAGE\nBYE\n"[..],
        &mut out,
        &mut ui,
        || None,
    )
    .unwrap();
    assert_eq!(
        out,
        b"OK ready\nOK\nOK\nS PIN_REPEATED\nD first\nOK\nD second\nOK\nOK\nOK\n"
    );
    assert_eq!(ui.prompts.len(), 2);
    assert_eq!(ui.prompts[0].repeat.as_deref(), Some("Again"));
    assert_eq!(ui.prompts[0].repeat_error, "Wrong value");
    assert!(ui.prompts[1].repeat.is_none() && ui.prompts[1].repeat_error.is_empty());
    assert_eq!(ui.messages.len(), 1);
    assert_eq!(ui.sent, 2);
}

#[test]
fn cancellation_and_reset_discard_repeat_and_never_claim_a_match() {
    let mut ui = Dialog::default();
    let mut out = Vec::new();
    run(
        &b"SETREPEAT Again\nGETPIN\nGETPIN\nSETREPEAT Again\nRESET\nGETPIN\n"[..],
        &mut out,
        &mut ui,
        || None,
    )
    .unwrap();
    assert!(!out.windows(2).any(|s| s == b"S " || s == b"D "));
    assert!(ui.prompts[0].repeat.is_some());
    assert!(ui.prompts[1..].iter().all(|p| p.repeat.is_none()));
}

#[test]
fn cancelling_a_notice_or_confirmation_discards_pending_repeat_settings() {
    for command in ["MESSAGE", "CONFIRM"] {
        let mut ui = Dialog {
            cancel_dialog: true,
            answers: vec!["fresh".into()],
            ..Default::default()
        };
        let input = format!("SETREPEAT Again\nSETREPEATERROR Mismatch\n{command}\nGETPIN\n");
        let mut out = vec![];
        run(input.as_bytes(), &mut out, &mut ui, || None).unwrap();
        assert_eq!(
            out,
            b"OK ready\nOK\nOK\nERR 83886179 canceled\nD fresh\nOK\n"
        );
        assert_eq!(ui.prompts.len(), 1);
        assert!(ui.prompts[0].repeat.is_none());
        assert!(ui.prompts[0].repeat_error.is_empty());
    }
}
