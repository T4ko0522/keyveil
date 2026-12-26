//! One allocation observer per helper test binary. Only public fixtures are written.
#[path = "secret_allocation.rs"]
mod allocation;
use rune_edit::SecretString;
use std::io::{self, Write};

// The allocator tracks a single allocation across all test threads.
static OBSERVER: std::sync::Mutex<()> = std::sync::Mutex::new(());

struct Reply<'a> {
    remaining: &'a [u8],
    fail_at: Option<usize>,
    flushed: bool,
}

impl Write for Reply<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        assert!(allocation::pending());
        if self.fail_at == Some(self.remaining.len()) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        assert_eq!(self.remaining[0], bytes[0]);
        self.remaining = &self.remaining[1..];
        Ok(1)
    }

    fn flush(&mut self) -> io::Result<()> {
        assert!(self.remaining.is_empty());
        allocation::observed(true);
        self.flushed = true;
        if self.fail_at == Some(0) {
            return Err(io::ErrorKind::BrokenPipe.into());
        }
        Ok(())
    }
}

pub fn verify(expected: &[u8], send: impl Fn(SecretString, &mut dyn Write) -> io::Result<()>) {
    let _guard = OBSERVER.lock().unwrap();
    drop(allocation::fixture());
    allocation::observed(false);
    let mut rejected = Vec::new();
    let error = send(allocation::fixture().into(), &mut rejected).unwrap_err();
    assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    assert!(rejected.is_empty());
    allocation::observed(true);
    for fail_at in (0..=expected.len()).map(Some).chain([None]) {
        let mut pin = allocation::fixture();
        pin.truncate(6);
        let mut reply = Reply {
            remaining: expected,
            fail_at,
            flushed: false,
        };
        let result = send(pin.into(), &mut reply);
        allocation::observed(true);
        assert_eq!(reply.flushed, matches!(fail_at, Some(0) | None));
        assert_eq!(
            result.err().map(|e| e.kind()),
            fail_at.map(|_| io::ErrorKind::BrokenPipe)
        );
        // A fresh request on a fresh client must contain only its own answer.
        let mut next = Vec::new();
        send(SecretString::new("654321"), &mut next).unwrap();
        let fresh = if expected.len() == 7 {
            &b"\x06654321"[..]
        } else {
            &b"654321"[..]
        };
        assert_eq!(next, fresh);
    }
}

pub fn verify_withdrawal(send: impl Fn(SecretString, &mut dyn Write) -> io::Result<()>) {
    let _guard = OBSERVER.lock().unwrap();
    let mut secret = allocation::fixture();
    secret.truncate(6);
    let mut destination = Vec::new();
    let result = send(secret.into(), &mut destination);
    assert!(matches!(
        result.unwrap_err().kind(),
        io::ErrorKind::Interrupted | io::ErrorKind::InvalidInput
    ));
    assert!(destination.is_empty());
    allocation::observed(true);
}
