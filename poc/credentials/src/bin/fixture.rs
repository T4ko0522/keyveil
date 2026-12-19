//! Scripted peer: synthetic input only, no agent or terminal access.
use poc_credentials::{Pin, Response, Session};
use std::{
    env,
    io::{self, BufRead, Write},
    process::ExitCode,
};
fn main() -> io::Result<ExitCode> {
    let mut session = Session::default();
    let mut out = io::stdout().lock();
    session.input.insert("x%y");
    if env::args().nth(1).as_deref() == Some("ssh") {
        return match env::var("SSH_ASKPASS_PROMPT").as_deref() {
            Ok("none") => Ok(ExitCode::SUCCESS),
            Ok(_) => Ok(ExitCode::FAILURE),
            Err(_) => {
                session
                    .input
                    .take_secret()
                    .expose_secret(|s| writeln!(out, "{s}"))?;
                Ok(ExitCode::SUCCESS)
            }
        };
    }
    writeln!(out, "OK ready")?;
    let mut remaining = 2;
    for line in io::stdin().lock().lines() {
        let line = line?;
        if line == "BYE" {
            writeln!(out, "OK")?;
            break;
        }
        match session.command(&line, Some((Pin::User, remaining))) {
            Ok(Response::Data(value)) => {
                write!(out, "D ")?;
                value.expose_secret(|text| -> io::Result<()> {
                    for byte in text.bytes() {
                        match byte {
                            b'%' | b'\n' | b'\r' => write!(out, "%{byte:02X}")?,
                            _ => out.write_all(&[byte])?,
                        }
                    }
                    Ok(())
                })?;
                writeln!(out, "\nOK")?;
                remaining = 1;
            }
            Ok(Response::Ok) => {
                if line.starts_with("SETERROR ") {
                    session.input.insert("discard");
                }
                writeln!(out, "OK")?
            }
            Err(_) => writeln!(out, "ERR 83886179 canceled")?,
        }
        out.flush()?;
    }
    Ok(ExitCode::SUCCESS)
}
