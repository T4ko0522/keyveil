//! Only one test in this binary owns the allocation observer.
#[path = "support/secret_allocation.rs"]
mod allocation;
use allocation::{fixture, observed, pending};
use keyveil_credentials::{askpass, pinentry};
use rune_edit::SecretString;
use std::io::{self, Write};

#[derive(Default)]
struct Dialog {
    sent: usize,
}
impl askpass::Ui for Dialog {
    fn input(&mut self, _: &str) -> Option<SecretString> {
        Some(fixture().into())
    }
    fn confirm(&mut self, _: &str) -> bool {
        unreachable!()
    }
    fn notify(&mut self, _: &str) {
        unreachable!()
    }
    fn response_sent(&mut self) {
        self.sent += 1;
    }
}
impl pinentry::Ui for Dialog {
    fn input(&mut self, _: pinentry::Prompt) -> Option<SecretString> {
        Some(fixture().into())
    }
    fn message(&mut self, _: pinentry::Prompt) -> bool {
        unreachable!()
    }
    fn confirm(&mut self, _: pinentry::Prompt) -> bool {
        unreachable!()
    }
    fn blocked(&mut self, _: pinentry::Prompt) {
        unreachable!()
    }
    fn response_sent(&mut self) {
        self.sent += 1;
    }
}

// Do not retain even the dummy output. Fail in the middle of the response,
// or block completion at the flush boundary after all writes succeeded.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Failure {
    None,
    Write,
    Flush,
}
struct Sink {
    accepted: usize,
    failure: Failure,
    flushed: bool,
}
impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = match self.failure {
            Failure::Write if self.accepted == 24 => return Err(io::ErrorKind::BrokenPipe.into()),
            Failure::Write => bytes.len().min(24 - self.accepted),
            _ => bytes.len(),
        };
        self.accepted += count;
        Ok(count)
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.accepted > 24 {
            self.flushed = true;
            assert!(!pending(), "response still owns the secret while flushing");
            observed(true);
            if self.failure == Failure::Flush {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
        }
        Ok(())
    }
}

#[test]
fn secrets_are_wiped_at_the_response_boundary() {
    polkit_values_are_scoped_to_the_native_call();
    secret_is_wiped_before_flush_and_on_partial_writes();
}

fn polkit_values_are_scoped_to_the_native_call() {
    use keyveil_credentials::memory::with_polkit_value;
    for invalid in ["a\0b", "\n", "\r"] {
        assert!(with_polkit_value(invalid, |_| panic!("invalid value sent")).is_none());
    }
    for value in ["dummy-cookie", "ダミー", ""] {
        for success in [false, true] {
            let result = with_polkit_value(value, |copy| {
                assert_eq!(copy.to_bytes(), value.as_bytes());
                allocation::track(copy.to_bytes_with_nul());
                assert!(pending());
                success
            });
            observed(true);
            assert_eq!(result, Some(success));
        }
    }
}

fn secret_is_wiped_before_flush_and_on_partial_writes() {
    drop(fixture());
    observed(false);
    for failure in [Failure::Write, Failure::Flush, Failure::None] {
        for pin in [false, true] {
            let mut ui = Dialog::default();
            let mut sink = Sink {
                accepted: 0,
                failure,
                flushed: false,
            };
            let result = if pin {
                pinentry::run(&b"GETPIN\n"[..], &mut sink, &mut ui, || None)
            } else {
                askpass::run(None, "test", &mut ui, &mut sink).map_err(|err| {
                    let askpass::Error::Output(e) = err else {
                        panic!("unexpected response error")
                    };
                    e
                })
            };
            observed(true);
            assert_eq!(sink.flushed, failure != Failure::Write);
            if failure == Failure::None {
                result.unwrap();
                assert_eq!(ui.sent, 1);
            } else {
                assert_eq!(result.unwrap_err().kind(), io::ErrorKind::BrokenPipe);
                assert_eq!(ui.sent, 0);
            }
        }
    }
}
