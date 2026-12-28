use serde::{Deserialize, Serialize};
use std::io;

#[derive(Serialize, Deserialize, Debug, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub enum Operation {
    Sign {
        key: Option<String>,
        armor: bool,
        detached: bool,
    },
    Decrypt,
}

impl Operation {
    pub fn validate(&self) -> io::Result<()> {
        if let Self::Sign { key: Some(key), .. } = self {
            let id = key.strip_suffix('!').unwrap_or(key);
            let id = id.strip_prefix("0x").unwrap_or(id);
            if !matches!(id.len(), 8 | 16 | 40 | 64) || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(io::ErrorKind::InvalidInput.into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_literal_key_identifiers_are_accepted_by_the_worker() {
        for (key, valid) in [
            ("0149ABEF", true),
            ("894c8f66754a290de29d9543aa2dd80ade909396!", true),
            ("--output", false),
            ("bad\nkey", false),
            ("", false),
            ("0x1234", false),
            ("a short name", false),
        ] {
            let request = Operation::Sign {
                key: Some(key.into()),
                armor: true,
                detached: true,
            };
            assert_eq!(request.validate().is_ok(), valid);
        }
    }
}
