use super::*;

#[test]
fn locked_and_final_attempts_wipe_the_answer_without_sending_it() {
    for remaining in [0, 1] {
        pin_response::verify_withdrawal(|secret, output| {
            piv::pin("yubico-piv-tool", Some(remaining)).respond(output, |_, _| Some(secret))
        });
        pin_response::verify_withdrawal(|secret, output| {
            PinRequest::pkcs11(
                "module.so",
                false,
                if remaining == 0 { 0x40000 } else { 0x20000 },
                6,
                8,
            )
            .respond(output, |_, _| Some(secret))
        });
    }
}

#[test]
fn pin_is_wiped_on_disconnect_and_before_flush() {
    pin_response::verify(b"QQQQQQ", |secret, output| {
        PinRequest::pkcs11("module.so", false, 0, 6, 8).respond(output, |_, _| Some(secret))
    });
    pin_response::verify(b"QQQQQQ", |secret, output| {
        piv::pin("yubico-piv-tool", Some(3)).respond(output, |_, _| Some(secret))
    });
}

#[test]
fn piv_returns_one_pin_or_leaves_the_destination_untouched() {
    for (answer, accepted) in [
        (Some("012345"), true),
        (Some("12345678"), true),
        (Some(""), false),
        (Some("12345"), false),
        (Some("123456789"), false),
        (Some("12\0abc"), false),
        (Some("12345\n"), false),
        (None, false),
    ] {
        let mut output = Vec::new();
        let written =
            piv::pin("yubico-piv-tool", Some(3)).respond(&mut output, |source, prompt| {
                assert_eq!(source, "yubico-piv-tool");
                assert_eq!(prompt.attempts, Attempts::Remaining(3));
                answer.map(SecretString::new)
            });
        assert_eq!(written.is_ok(), accepted);
        if accepted {
            let bytes = answer.unwrap().as_bytes();
            assert_eq!(output, bytes);
        } else {
            assert!(output.is_empty());
        }
    }
}

#[test]
fn pkcs11_obeys_token_limits_and_does_not_invent_an_attempt_count() {
    for (flags, expected, accepted) in [
        (0, Attempts::Unknown, true),
        (0x10000, Attempts::Unknown, true),
        (0x30000, Attempts::Last, false),
        (0x70000, Attempts::Locked, false),
    ] {
        let mut output = Vec::new();
        let request = PinRequest::pkcs11("module.so", true, flags, 3, 5);
        let result = request.respond(&mut output, |source, prompt| {
            assert_eq!(source, "pkcs11-tool");
            assert_eq!(prompt.attempts, expected);
            assert_eq!(prompt.pin_notice.is_some(), flags == 0x10000);
            assert!(prompt.description.contains("module.so"));
            Some(SecretString::new("word"))
        });
        assert_eq!(result.is_ok(), accepted);
        if !accepted {
            assert!(output.is_empty());
        }
    }
    for value in ["", "aa", "bbbbbb"] {
        assert!(
            PinRequest::pkcs11("module.so", false, 0, 3, 5)
                .respond(Vec::new(), |_, _| Some(SecretString::new(value)))
                .is_err()
        );
    }
}

#[test]
fn piv_blocks_locked_and_final_attempts() {
    for (remaining, expected, allowed) in [
        (Some(0), Attempts::Locked, false),
        (Some(1), Attempts::Last, false),
        (Some(2), Attempts::Warning, true),
        (None, Attempts::Unknown, true),
    ] {
        let mut output = Vec::new();
        let client = if remaining.is_none() {
            "age"
        } else {
            "yubico-piv-tool"
        };
        let result = piv::pin(client, remaining).respond(&mut output, |source, prompt| {
            assert_eq!(source, client);
            assert_eq!(prompt.attempts, expected);
            Some(SecretString::new("012345"))
        });
        assert_eq!(result.is_ok(), allowed);
        assert_eq!(output, if allowed { &b"012345"[..] } else { &[] });
    }
}

#[test]
fn closed_clients_cannot_start_a_dialog() {
    let mut output = Vec::new();
    let error = piv::pin("age", None).run(&mut output, || true).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotConnected);
    assert!(output.is_empty());
    let (client, stream) = std::os::unix::net::UnixStream::pair().unwrap();
    drop(client);
    let error = piv::touch("age", stream).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::NotConnected);
}

#[test]
fn a_failed_pin_response_flush_cannot_be_reported_as_complete() {
    struct BrokenReply;
    impl std::io::Write for BrokenReply {
        fn write(&mut self, data: &[u8]) -> io::Result<usize> {
            Ok(data.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }
    let result = piv::pin("yubico-piv-tool", Some(3))
        .respond(BrokenReply, |_, _| Some(SecretString::new("012345")));
    assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
}
