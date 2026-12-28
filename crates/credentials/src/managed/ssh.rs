//! SSH requests reference aliases and key names from the system configuration.
use super::DENIED;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io};

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum Operation {
    Connect {
        name: String,
        user: Option<String>,
        port: Option<u16>,
        tty: Option<bool>,
    },
    Sign {
        key: String,
    },
    Public {
        key: String,
    },
    Add {
        key: String,
    },
    Remove {
        key: String,
    },
    Test {
        key: String,
    },
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub keys: Vec<String>,
    pub destinations: BTreeMap<String, Destination>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    pub host: String,
    pub user: String,
    pub port: u16,
    pub identity: Option<String>,
}

fn literal(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 253
        && !value.starts_with(['-', '.'])
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}

impl Policy {
    pub fn validate(&self) -> io::Result<()> {
        if self.keys.iter().all(|key| literal(key))
            && self.destinations.iter().all(|(name, d)| {
                literal(name)
                    && literal(&d.user)
                    && d.port != 0
                    && (literal(&d.host) || d.host.parse::<std::net::IpAddr>().is_ok())
                    && d.identity
                        .as_ref()
                        .is_none_or(|key| self.keys.contains(key))
            })
        {
            Ok(())
        } else {
            Err(DENIED.into())
        }
    }

    pub fn authorize(&self, op: &Operation) -> io::Result<()> {
        self.validate()?;
        let allowed = match op {
            Operation::Connect {
                name, user, port, ..
            } => self.destinations.get(name).is_some_and(|dest| {
                user.as_ref().is_none_or(|u| *u == dest.user) && port.is_none_or(|p| p == dest.port)
            }),
            Operation::Sign { key }
            | Operation::Public { key }
            | Operation::Add { key }
            | Operation::Remove { key }
            | Operation::Test { key } => self.keys.contains(key),
        };
        if allowed { Ok(()) } else { Err(DENIED.into()) }
    }
}

pub fn parse(args: &[String]) -> io::Result<Operation> {
    let invalid = io::ErrorKind::InvalidInput;
    let (dest, flags) = args.split_last().ok_or(invalid)?;
    let (mut user, name) = match dest.split_once('@') {
        Some((user, name)) => (Some(user.to_owned()), name),
        None => (None, dest.as_str()),
    };
    let (mut port, mut tty) = (None, None);
    let mut flags = flags.iter();
    while let Some(flag) = flags.next() {
        match flag.as_str() {
            "--" if flags.len() == 0 => break,
            "-t" | "-T" if tty.is_none() => tty = Some(flag == "-t"),
            "-l" if user.is_none() => user = Some(flags.next().ok_or(invalid)?.clone()),
            "-p" if port.is_none() => {
                port = Some(flags.next().ok_or(invalid)?.parse().map_err(|_| invalid)?)
            }
            _ => return Err(invalid.into()),
        }
    }
    if !literal(name) || user.as_deref().is_some_and(|u| !literal(u)) || port == Some(0) {
        return Err(invalid.into());
    }
    Ok(Operation::Connect {
        name: name.into(),
        user,
        port,
        tty,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn policy() -> Policy {
        serde_json::from_str(r#"{"keys":["main"],"destinations":{"work":{"host":"example.invalid","user":"alice","port":2222,"identity":"main"}}}"#).unwrap()
    }
    #[test]
    fn only_registered_operations_and_identities_are_authorized() {
        let p = policy();
        for (args, ok) in [
            ("work", true),
            ("-T alice@work", true),
            ("-p 2222 -l alice work", true),
            ("-p 22 work", false),
            ("other@work", false),
            ("example.invalid", false),
            ("-o ProxyCommand=other work", false),
            ("-i /tmp/key work", false),
            ("--connected 1", false),
            ("work -o", false),
            ("work extra", false),
        ] {
            let args = args
                .split_whitespace()
                .map(String::from)
                .collect::<Vec<_>>();
            assert_eq!(
                parse(&args).is_ok_and(|op| p.authorize(&op).is_ok()),
                ok,
                "{args:?}"
            );
        }
        for key in ["../main", "/tmp/key", "-o", "..", "other", "ma\nin"] {
            assert!(p.authorize(&Operation::Sign { key: key.into() }).is_err());
        }
        assert!(p.authorize(&Operation::Add { key: "main".into() }).is_ok());
    }
    #[test]
    fn policy_does_not_accept_command_line_options_or_shell_expressions() {
        for bad in [
            "-F",
            "host path",
            "name;command",
            "$(test)",
            "/bad",
            "a\nb",
            "%h",
            "*",
        ] {
            let mut p = policy();
            p.destinations.get_mut("work").unwrap().host = bad.into();
            assert!(p.validate().is_err());
        }
    }
}
