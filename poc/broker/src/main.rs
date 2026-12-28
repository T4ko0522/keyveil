#![forbid(unsafe_code)]

use rustix::process::geteuid;
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Read, Write},
};
mod fixture;
mod service;

const PUBLIC: &str = "/run/keyveil-p17/public.sock";
const PRIVATE: &str = "/run/keyveil-p17/private.sock";
const FRAME: usize = 128;

fn write_message(mut dest: impl Write, value: impl Serialize) -> io::Result<()> {
    let mut buf = [b' '; FRAME];
    serde_json::to_writer(&mut buf[..], &value)?;
    dest.write_all(&buf)?;
    dest.flush()
}

fn read_message<T: DeserializeOwned>(mut src: impl Read) -> io::Result<T> {
    let mut buf = [0; FRAME];
    src.read_exact(&mut buf)?;
    Ok(serde_json::from_slice(&buf)?)
}

fn main() -> io::Result<()> {
    // The fixture is only meaningful inside the dedicated disposable guest.
    if fs::read_to_string("/etc/keyveil-p17")?.trim() != "p17-v1" {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let status = fs::read_to_string("/proc/self/status")?;
    for (field, expected) in [("CapEff:", "0000000000000000"), ("NoNewPrivs:", "1")] {
        assert!(
            status
                .lines()
                .any(|l| l.strip_prefix(field).is_some_and(|v| v.trim() == expected))
        );
    }
    match (std::env::args().nth(1).as_deref(), geteuid().as_raw()) {
        (Some("broker"), 1300) => service::run(),
        (Some("driver"), 1400) => fixture::drive(),
        (Some("relay"), uid @ (1100 | 1301..=1304)) => fixture::relay(uid),
        _ => Err(io::ErrorKind::PermissionDenied.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use keyveil_broker_poc::{Purpose, Reply, Request};

    #[test]
    fn the_maximum_pending_frame_round_trips_and_truncation_fails() {
        let pending = Reply::Pending(Request {
            id: [255; 16],
            purpose: Purpose::Launch(255),
        });
        let mut buf = Vec::new();
        write_message(&mut buf, pending).unwrap();
        assert_eq!(read_message::<Reply>(&buf[..]).unwrap(), pending);
        assert!(read_message::<Reply>(&buf[..FRAME - 1]).is_err());
    }
}
