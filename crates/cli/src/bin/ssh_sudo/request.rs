//! No shell syntax crosses the SSH command line. Both peers reconstruct the
//! same request from a bounded JSON array and compare literal argument boundaries.
use keyveil_agent::Invocation;
use std::{io, net::Ipv6Addr, path::Path};

pub const LIMIT: usize = 8192;
pub const INVALID: io::ErrorKind = io::ErrorKind::InvalidInput;

pub struct Request {
    pub host: String,
    pub port: u16,
    pub login: String,
    pub user: String,
    pub inv: Invocation,
}

fn account(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

fn host(name: &str) -> bool {
    name.parse::<Ipv6Addr>().is_ok()
        || (name.len() <= 253
            && name.split('.').all(|label| {
                (1..=63).contains(&label.len())
                    && !label.starts_with('-')
                    && !label.ends_with('-')
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            }))
}

fn absolute(path: &str) -> bool {
    Path::new(path).is_absolute()
        && (path == "/" || path[1..].split('/').all(|s| !matches!(s, "" | "." | "..")))
}

impl Request {
    pub fn parse(args: &[String]) -> io::Result<Self> {
        let (mut target, mut port, mut login, mut user, mut cwd, mut impact) =
            (None, None, None, None, None, None);
        let mut rest = args;
        while let [flag, value, tail @ ..] = rest {
            let field = match flag.as_str() {
                "--host" => &mut target,
                "--port" => &mut port,
                "--login" => &mut login,
                "--user" => &mut user,
                "--cwd" => &mut cwd,
                "--impact" => &mut impact,
                "--" => break,
                _ => return Err(INVALID.into()),
            };
            if field.replace(value.as_str()).is_some() {
                return Err(INVALID.into());
            }
            rest = tail;
        }
        if rest.first().map(String::as_str) != Some("--") {
            return Err(INVALID.into());
        }
        let request = Self::from_parts(
            target.ok_or(INVALID)?,
            port.unwrap_or("22"),
            login.ok_or(INVALID)?,
            user.unwrap_or("root"),
            cwd.ok_or(INVALID)?,
            impact.ok_or(INVALID)?,
            &rest[1..],
        )?;
        request.encode()?;
        Ok(request)
    }

    fn from_parts(
        hostname: &str,
        port: &str,
        login: &str,
        user: &str,
        cwd: &str,
        impact: &str,
        command: &[String],
    ) -> io::Result<Self> {
        let port = port.parse::<u16>().map_err(|_| INVALID)?;
        if port == 0
            || !host(hostname)
            || !account(login)
            || !account(user)
            || !absolute(cwd)
            || !command.first().is_some_and(|p| p != "/" && absolute(p))
        {
            return Err(INVALID.into());
        }
        let mut args = vec!["--impact".into(), impact.into(), "--".into()];
        args.extend_from_slice(command);
        let inv = Invocation::parse(&args, cwd.into()).map_err(|_| INVALID)?;
        Ok(Self {
            host: hostname.into(),
            port,
            login: login.into(),
            user: user.into(),
            inv,
        })
    }

    pub fn encode(&self) -> io::Result<String> {
        let fields = [
            "keyveil-ssh-v1",
            &self.host,
            &self.port.to_string(),
            &self.login,
            &self.user,
            self.inv.cwd.to_str().ok_or(INVALID)?,
            &self.inv.impact,
            self.inv.executable.to_str().ok_or(INVALID)?,
        ];
        let line = serde_json::to_string(
            &fields
                .into_iter()
                .chain(self.inv.arguments.iter().map(String::as_str))
                .collect::<Vec<_>>(),
        )?;
        if line.len() > LIMIT - 128 {
            return Err(INVALID.into());
        }
        Ok(line)
    }

    pub fn decode(line: &str) -> io::Result<Self> {
        let fields: Vec<String> = serde_json::from_str(line)?;
        let [version, host, port, login, user, cwd, impact, command @ ..] = fields.as_slice()
        else {
            return Err(INVALID.into());
        };
        let request = Self::from_parts(host, port, login, user, cwd, impact, command)?;
        if version != "keyveil-ssh-v1" || request.encode()? != line {
            return Err(INVALID.into());
        }
        Ok(request)
    }

    pub fn approve(&self, id: &str) -> io::Result<String> {
        Ok(format!("approve {id} {}", self.encode()?))
    }

    pub fn accepts(&self, id: &str, reply: &str) -> bool {
        self.approve(id).is_ok_and(|expected| expected == reply)
    }

    pub fn description(&self, ja: bool) -> String {
        let (impact, directory, command) = if ja {
            ("影響", "作業場所", "コマンド")
        } else {
            ("Impact", "Directory", "Command")
        };
        let host = if self.host.contains(':') {
            format!("[{}]", self.host)
        } else {
            self.host.clone()
        };
        format!(
            "{}@{host}:{} → {}\n{impact}  {:?}\n{directory}  {:?}\n{command}  {}",
            self.login,
            self.port,
            self.user,
            self.inv.impact,
            self.inv.cwd,
            self.inv.display_arguments()
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> Vec<String> {
        [
            "--host",
            "dev.example",
            "--login",
            "alice",
            "--port",
            "2222",
            "--user",
            "root",
            "--cwd",
            "/var/tmp",
            "--impact",
            "check\naccess",
            "--",
            "/bin/echo",
            "",
            "$HOME",
            "a b",
            "x\ny",
            "\"",
        ]
        .map(String::from)
        .to_vec()
    }

    #[test]
    fn invalid_targets_and_ambiguous_commands_fail_before_connecting() {
        for (i, value) in [
            (1, "-oProxyCommand=x"),
            (1, "one@two"),
            (1, "bad\nname"),
            (3, "-lroot"),
            (5, "0"),
            (5, "65536"),
            (7, "a b"),
            (9, "/tmp/../var"),
            (9, "relative"),
            (11, "   "),
            (13, "/bin//true"),
            (13, "relative"),
            (14, "bad\0value"),
        ] {
            let mut args = example();
            args[i] = value.into();
            assert!(Request::parse(&args).is_err(), "accepted {i} {value:?}");
        }
        let mut args = example();
        args.extend(["x".repeat(LIMIT)]);
        assert!(Request::parse(&args).is_err());
        let mut args = example();
        args.splice(..0, ["--host".to_owned(), "second".to_owned()]);
        assert!(Request::parse(&args).is_err());
        assert!(
            Request::decode(
                r#"["keyveil-ssh-v1","dev","22","alice","root","/","untrusted","echo"]"#
            )
            .is_err()
        );
    }

    #[test]
    fn only_the_displayed_target_and_literal_arguments_can_be_approved() {
        let request = Request::parse(&example()).unwrap();
        let restored = Request::decode(&request.encode().unwrap()).unwrap();
        let id = "12345678-1234-4321-baaa-123456789012";
        assert_eq!(
            restored.description(false),
            "alice@dev.example:2222 → root\nImpact  \"check\\naccess\"\nDirectory  \"/var/tmp\"\nCommand  \"/bin/echo\" \"\" \"$HOME\" \"a b\" \"x\\ny\" \"\\\"\""
        );
        let approve = request.approve(id).unwrap();
        assert!(restored.accepts(id, &approve));
        assert!(!restored.accepts("abcdef01-1234-4321-baaa-123456789012", &approve));
        for i in [1, 3, 5, 7, 9, 11, 13, 14, 15, 16, 17, 18] {
            let mut changed = example();
            changed[i].push('1');
            assert!(!Request::parse(&changed).unwrap().accepts(id, &approve));
        }
    }
}
