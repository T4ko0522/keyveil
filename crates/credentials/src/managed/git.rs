//! A Git operation names exactly one registered HTTPS repository.
use super::DENIED;
use serde::{Deserialize, Serialize};
use std::io;

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
pub enum Direction {
    Fetch,
    Push,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Operation {
    pub url: String,
    pub direction: Direction,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub repositories: Vec<String>,
    pub ca_file: String,
}

impl Policy {
    pub fn authorize(&self, op: &Operation) -> io::Result<()> {
        if !self.repositories.contains(&op.url) || !repository(&op.url) {
            return Err(DENIED.into());
        }
        Ok(())
    }
}

pub const REPOSITORY: &str = "KEYVEIL_GIT_REPOSITORY";

/// The broker and the private credential helper must parse the same literal.
/// Exclude URL encodings, userinfo and syntaxes libcurl or Git could normalize.
fn components(url: &str) -> Option<(&str, &str)> {
    let (authority, path) = url.strip_prefix("https://")?.split_once('/')?;
    let host = match authority.split_once(':') {
        Some((host, port)) => {
            let n = port.parse::<u16>().ok()?;
            if n == 0 || n.to_string() != port {
                return None;
            }
            host
        }
        None => authority,
    };
    let valid = url.len() <= 512
        && host.len() <= 253
        && host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
        && path.split('/').all(|part| {
            !matches!(part, "" | "." | "..")
                && part
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
        });
    valid.then_some((authority, path))
}

pub fn repository(url: &str) -> bool {
    components(url).is_some()
}

/// Validate Git's credential protocol independently of the remote-helper URL.
/// Neither an arbitrary prompt nor a replacement URL can select a recipient.
pub fn matches_request(url: &str, request: &str) -> bool {
    let (Some((authority, path)), Some(body)) = (components(url), request.strip_suffix("\n"))
    else {
        return false;
    };
    // Git closes the helper pipe after the last line. An explicit blank
    // terminator is optional when EOF has already been observed.
    let body = body.strip_suffix('\n').unwrap_or(body);
    if body.contains(['\r', '\0']) {
        return false;
    }
    let (mut protocol, mut host, mut repo) = (None, None, None);
    for line in body.split('\n') {
        let Some((key, value)) = line.split_once('=') else {
            return false;
        };
        match key {
            "protocol" if protocol.is_none() => protocol = Some(value),
            "host" if host.is_none() => host = Some(value),
            "path" if repo.is_none() => repo = Some(value),
            "wwwauth[]" | "capability[]" => (),
            _ => return false,
        }
    }
    (protocol, host, repo) == (Some("https"), Some(authority), Some(path))
}

#[cfg(test)]
mod tests {
    use super::*;
    const URL: &str = "https://git.example.invalid:8443/owner/repo.git";

    #[test]
    fn repository_requires_an_exact_registered_https_target() {
        let policy = Policy {
            repositories: vec![URL.into()],
            ca_file: "/ca".into(),
        };
        for (url, allowed) in [
            (URL, true),
            (
                "https://git.example.invalid:8443/owner/repo.git/other",
                false,
            ),
            ("https://git.example.invalid/owner/repo.git", false),
            ("https://other.example.invalid:8443/owner/repo.git", false),
        ] {
            for direction in [Direction::Fetch, Direction::Push] {
                assert_eq!(
                    policy
                        .authorize(&Operation {
                            url: url.into(),
                            direction
                        })
                        .is_ok(),
                    allowed
                );
            }
        }
        assert!(repository("https://127.0.0.1:443/team/project"));
        assert!(repository("https://git.example.invalid/repo.git"));
        for url in [
            "http://host/path",
            "https://user@host/path",
            "https://host",
            "https://host/",
            "https://host/path/",
            "https://host:0/path",
            "https://host:65536/path",
            "https://host:a/path",
            "https://-o/path",
            "https://host//path",
            "https://host/../path",
            "https://host/%2fpath",
            "https://host/dir/./path",
            "https://host/path?a",
            "https://host/path#x",
            "https://host/path\n",
            "https://host/path;arg",
            "file:///path",
        ] {
            assert!(!repository(url));
        }
    }

    #[test]
    fn credential_context_includes_protocol_host_port_and_path() {
        let request = "protocol=https\nhost=git.example.invalid:8443\npath=owner/repo.git\nwwwauth[]=Basic\n\n";
        assert!(matches_request(URL, request));
        assert!(matches_request(URL, request.strip_suffix('\n').unwrap()));
        for changed in [
            request.replace("https", "http"),
            request.replace(":8443", ""),
            request.replace("owner", "other"),
            request.replace("path", "other"),
            request.replace("wwwauth[]", "host"),
            request.replace("wwwauth[]", "url"),
            request.replace("wwwauth[]", "username"),
            request.replace("wwwauth[]", "password"),
            request.replace("wwwauth[]", "path"),
            request.replace("wwwauth[]", "protocol"),
            request.replace("\n\n", ""),
        ] {
            assert!(!matches_request(URL, &changed));
        }
    }
}
