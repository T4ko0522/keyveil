#[cfg(test)]
use rune_edit::Ime;
use rune_edit::SecretInput;
#[test]
fn no_replay() {
    let mut session = Session::default();
    session.input.insert("dummy");
    assert!(session.command("GETPIN", None).is_ok());
    assert!(session.input.is_empty());
    assert!(session.command("GETPIN", None).is_err());
}

#[derive(Default)]
pub struct Session {
    pin: Pin,
    warning: bool,
    confirmed: bool,
    pub input: SecretInput,
    desc: String,
    prompt: String,
    error: String,
}
#[derive(Debug)]
pub enum Response {
    Ok,
    Data(rune_edit::SecretString),
}
impl Session {
    pub fn command(
        &mut self,
        line: &str,
        counter: Option<(Pin, u8)>,
    ) -> Result<Response, Cancelled> {
        let (cmd, value) = line.split_once(' ').unwrap_or((line, ""));
        let remaining = counter.filter(|(p, _)| *p == self.pin).map(|(_, v)| v);
        self.warning = cmd == "GETPIN" && remaining == Some(2);
        match cmd {
            "SETDESC" => self.desc = value.into(),
            "SETPROMPT" => self.prompt = value.into(),
            "SETERROR" => {
                self.input.clear_and_hide();
                self.error = value.into();
            }
            "RESET" => *self = Self::default(),
            "CONFIRM" if std::mem::take(&mut self.confirmed) => self.input.clear_and_hide(),
            "GETPIN" if !matches!(remaining, Some(0 | 1)) && !self.input.is_empty() => {
                return Ok(Response::Data(self.input.take_secret()));
            }
            _ => {
                self.input.clear_and_hide();
                return Err(Cancelled);
            }
        }
        Ok(Response::Ok)
    }
}
#[test]
fn secure_field() {
    use rune_edit::{Key, KeyEvent, Mods};
    let mut s = SecretInput::empty().focused(true);
    s.paste("du\nmmy");
    s.with_display(|v| assert_eq!(v, "•••••"));
    assert!(!format!("{s:?}").contains("dummy"));
    s.set_selection(0, s.len());
    for c in ['c', 'x', 'z'] {
        let out = s.key(
            &KeyEvent {
                key: Key::Command(c),
                mods: Mods {
                    cmd: true,
                    ctrl: true,
                    ..Default::default()
                },
            },
            None,
        );
        assert!(out.copy.is_none());
    }
    s.ime(&Ime::Preedit("test".into(), None, vec![]));
    s.ime(&Ime::Commit("test".into()));
    s.expose_secret(|v| assert!(v == "dummy"));
}
#[test]
fn assuan() {
    for kind in [Pin::User, Pin::Admin, Pin::Fido] {
        for (desc, prompt, error) in [("署名", "暗証番号", "再試行 1"), ("Sign", "PIN", "retry 1")]
        {
            for n in [Some(3), Some(2), Some(1), Some(0), None] {
                let mut s = Session::default();
                for line in [
                    format!("SETDESC {desc}"),
                    format!("SETPROMPT {prompt}"),
                    format!("SETERROR {error}"),
                ] {
                    s.command(&line, None).unwrap();
                }
                assert_eq!(s.prompt, prompt);
                s.input.insert("dummy");
                s.pin = kind;
                let response = s.command("GETPIN", n.map(|v| (kind, v)));
                assert_eq!(s.warning, n == Some(2));
                assert!(s.input.is_empty());
                if matches!(n, Some(0 | 1)) {
                    assert!(response.is_err())
                } else if let Ok(Response::Data(data)) = response {
                    data.expose_secret(|v| assert!(v == "dummy"))
                } else {
                    panic!()
                }
                assert!(s.command("CONFIRM", None).is_err());
                s.confirmed = true;
                assert!(s.command("CONFIRM", None).is_ok());
                assert!(s.command("CONFIRM", None).is_err());
            }
        }
    }
}
#[derive(Default, PartialEq, Clone, Copy)]
pub enum Pin {
    #[default]
    User,
    Admin,
    Fido,
}

#[test]
fn interrupt_and_change_pin() {
    for cmd in ["RESET", "CANCEL", "LOCK", "DISCONNECT", "COLLAPSE"] {
        let mut s = Session::default();
        s.input.insert("dummy");
        let _ = s.command(cmd, None);
        assert!(s.command("GETPIN", None).is_err());
        s.input.insert("new");
        assert!(s.command("GETPIN", Some((Pin::Admin, 1))).is_ok());
    }
}

#[test]
fn ssh_askpass() {
    fn answer(
        prompt: Option<&str>,
        s: &mut Session,
        mut output: impl std::io::Write,
    ) -> Result<(), Cancelled> {
        match prompt {
            Some("confirm") => s.command("CONFIRM", None).map(|_| ()),
            Some("none") => {
                s.input.clear_and_hide();
                Ok(())
            }
            None => match s.command("GETPIN", None)? {
                Response::Data(v) => {
                    v.expose_secret(|text| writeln!(output, "{text}").map_err(|_| Cancelled))
                }
                _ => Err(Cancelled),
            },
            _ => Err(Cancelled),
        }
    }
    let mut s = Session::default();
    let mut bytes = vec![];
    s.input.insert("dummy");
    assert!(answer(Some("confirm"), &mut s, &mut bytes).is_err());
    s.confirmed = true;
    answer(Some("confirm"), &mut s, &mut bytes).unwrap();
    answer(Some("none"), &mut s, &mut bytes).unwrap();
    assert!(bytes.is_empty());
    s.input.insert("dummy");
    answer(None, &mut s, &mut bytes).unwrap();
    assert!(bytes == b"dummy\n");
    assert!(answer(None, &mut s, &mut bytes).is_err());
}

#[derive(Debug)]
pub struct Cancelled;
