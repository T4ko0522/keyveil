use keyveil_daemon::{TouchEvent, confirms_touch, read_frame};
use std::io::BufRead;

pub(super) fn waiting_finished(mut input: impl BufRead) -> bool {
    read_frame(&mut input).is_ok_and(|line| line == b"ended\n")
}

pub(super) fn confirmed(mut input: impl BufRead, id: &str) -> bool {
    let Ok(frame) = read_frame(&mut input) else {
        return false;
    };
    let Some(request) = frame
        .strip_prefix(b"confirmed ")
        .and_then(|s| s.strip_suffix(b"\n"))
        .and_then(|s| std::str::from_utf8(s).ok())
    else {
        return false;
    };
    confirms_touch(
        &TouchEvent::Confirmed {
            request: request.into(),
        },
        id,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_explicit_confirmation_for_this_request_counts() {
        for data in [
            "",
            "confirmed b\n",
            "confirmed a",
            "ended a\n",
            "confirmed a b\n",
        ] {
            assert!(!confirmed(data.as_bytes(), "a"));
        }
        assert!(confirmed(&b"confirmed a\n"[..], "a"));
    }

    #[test]
    fn waiting_completion_requires_an_explicit_end_frame() {
        for input in ["", "ended", "cancelled\n", "confirmed a\n"] {
            assert!(!waiting_finished(input.as_bytes()));
        }
        assert!(waiting_finished(&b"ended\n"[..]));
    }
}
