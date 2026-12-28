//! The response socket is shared only by a managed adapter and the verified
//! renderer. No credential is serialized into the public operation protocol.
use super::{DENIED, LIMIT, Role, wire};
use crate::pinentry::Prompt;
use rune_edit::SecretString;
use rustix::{net::sockopt::socket_peercred, process::geteuid};
use serde::{Deserialize, Serialize};
use std::{
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    time::Duration,
};
use zeroize::Zeroizing;

#[derive(Serialize, Deserialize)]
pub enum Dialog {
    GitUsername,
    GitPassword,
    Password(String),
    Confirmation(String),
    Notice(String),
    Input(Prompt),
    Confirm(Prompt),
    Message(Prompt),
    Blocked(Prompt),
}

pub enum Answer {
    Accepted,
    Input(SecretString),
}

const MAX_SECRET: usize = 4096;

/// One request, one answer and at most one delivery acknowledgement.
pub struct Receipt(UnixStream);
impl Receipt {
    pub fn sent(mut self) {
        let _ = self.0.write_all(b"D");
    }
}

pub fn request(role: Role, dialog: Dialog) -> io::Result<(Answer, Receipt)> {
    role.require_owner()?;
    request_on(UnixStream::connect(role.socket())?, dialog)
}

pub const OWNER: &str = "KEYVEIL_OPERATION_OWNER";
/// The numeric ID routes connections. It does not confer authorization.
pub fn channel(role: Role, kind: u8) -> io::Result<UnixStream> {
    role.require_owner()?;
    let id = std::env::var(OWNER)
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|id| *id > 1)
        .ok_or(DENIED)?;
    let mut socket = UnixStream::connect(role.private_channel(id))?;
    let peer = socket_peercred(&socket)?;
    if peer.uid != geteuid() || peer.pid.as_raw_nonzero().get() as u32 != id {
        return Err(DENIED.into());
    }
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    socket.write_all(&[kind])?;
    Ok(socket)
}

pub fn request_on(mut stream: UnixStream, dialog: Dialog) -> io::Result<(Answer, Receipt)> {
    if socket_peercred(&stream)?.uid != geteuid() {
        return Err(DENIED.into());
    }
    stream.set_read_timeout(Some(LIMIT))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    wire::send(&mut stream, &dialog)?;
    let answer = receive(&mut stream)?;
    Ok((answer, Receipt(stream)))
}

fn receive(input: &mut impl Read) -> io::Result<Answer> {
    let mut kind = [0];
    input.read_exact(&mut kind)?;
    match kind[0] {
        b'A' => Ok(Answer::Accepted),
        b'P' => {
            let mut len = [0; 2];
            input.read_exact(&mut len)?;
            let n = usize::from(u16::from_be_bytes(len));
            if n > MAX_SECRET {
                return Err(DENIED.into());
            }
            let mut buf = Zeroizing::new(vec![0u8; n]);
            input.read_exact(&mut buf)?;
            let text = std::str::from_utf8(&buf).map_err(|_| DENIED)?;
            Ok(Answer::Input(SecretString::from(text)))
        }
        _ => Err(DENIED.into()),
    }
}

pub fn deliver(output: &mut UnixStream, answer: Answer) -> io::Result<()> {
    match answer {
        Answer::Accepted => output.write_all(b"A")?,
        Answer::Input(secret) => secret.expose_secret(|text| -> io::Result<()> {
            if text.len() > MAX_SECRET {
                return Err(DENIED.into());
            }
            output.write_all(b"P")?;
            output.write_all(&(text.len() as u16).to_be_bytes())?;
            output.write_all(text.as_bytes())
        })?,
    }
    let mut ack = [0];
    output.read_exact(&mut ack)?;
    if ack != *b"D" {
        return Err(DENIED.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_or_incomplete_answers_do_not_authorize_delivery() {
        for input in [&b"X"[..], b"P\xff\xff", b"P\0\x02a", b"P\0\x01\xff"] {
            assert!(receive(&mut &input[..]).is_err());
        }
    }
    #[test]
    fn delivery_requires_an_ack_from_the_original_adapter() {
        let (mut sender, mut receiver) = UnixStream::pair().unwrap();
        let worker = std::thread::spawn(move || {
            deliver(&mut sender, Answer::Input(SecretString::from("sample")))
        });
        let Answer::Input(value) = receive(&mut receiver).unwrap() else {
            panic!()
        };
        assert!(value.expose_secret(|s| s == "sample"));
        drop(receiver);
        assert!(worker.join().unwrap().is_err());
    }
}
