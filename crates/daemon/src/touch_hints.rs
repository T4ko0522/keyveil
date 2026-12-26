//! Fixed-width yubikey-touch-detector hints. A wait has neither a request ID
//! nor a result. Only OpenPGP is eligible for notifications in keyveild.
use std::{
    io,
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Default)]
enum Wait {
    #[default]
    Idle,
    Active(Instant),
    Suppressed,
}

impl Wait {
    fn waiting(&self, now: Instant) -> bool {
        matches!(self, Self::Active(start) if now.duration_since(*start) < TIMEOUT)
    }
}

#[derive(Default)]
pub struct Hints {
    openpgp: Wait,
    u2f_or_fido2: Wait,
    hmac: Wait,
}

impl Hints {
    pub fn observe(&mut self, frame: &[u8; 5], now: Instant) -> io::Result<()> {
        let wait = match &frame[..4] {
            b"GPG_" => &mut self.openpgp,
            b"U2F_" => &mut self.u2f_or_fido2,
            b"MAC_" => &mut self.hmac,
            _ => return Err(io::ErrorKind::InvalidData.into()),
        };
        match frame[4] {
            b'0' => *wait = Wait::Idle,
            b'1' if matches!(wait, Wait::Idle) => *wait = Wait::Active(now),
            b'1' => (),
            _ => return Err(io::ErrorKind::InvalidData.into()),
        }
        Ok(())
    }

    /// An incomplete start seen while locked must stay suppressed after unlock.
    pub fn suppress(&mut self, partial: &[u8]) {
        for (wait, start) in [
            (&mut self.openpgp, b"GPG_1"),
            (&mut self.u2f_or_fido2, b"U2F_1"),
            (&mut self.hmac, b"MAC_1"),
        ] {
            if matches!(wait, Wait::Active(_))
                || (!partial.is_empty() && start.starts_with(partial))
            {
                *wait = Wait::Suppressed;
            }
        }
    }

    pub fn disconnect(&mut self) {
        // OpenPGP accepts fresh starts on a new stream. For the two unverified
        // sources, wait for an explicit end even if their start may have been lost.
        self.openpgp = Wait::Idle;
        self.u2f_or_fido2 = Wait::Suppressed;
        self.hmac = Wait::Suppressed;
    }

    pub fn openpgp_waiting(&self, now: Instant) -> bool {
        self.openpgp.waiting(now)
    }

    pub fn u2f_or_fido2_waiting(&self, now: Instant) -> bool {
        self.u2f_or_fido2.waiting(now)
    }

    pub fn hmac_waiting(&self, now: Instant) -> bool {
        self.hmac.waiting(now)
    }
}
