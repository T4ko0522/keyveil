//! Codex user settings are hints. Never retain arbitrary config keys or log parse errors.
use super::{Identity, ModelOrigin, Source, options::public_model, provider::endpoint};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{ErrorKind, Read},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

#[derive(Default, Deserialize)]
struct Config {
    model: Option<String>,
    model_provider: Option<String>,
    oss_provider: Option<String>,
    openai_base_url: Option<String>,
    #[serde(default)]
    model_providers: BTreeMap<String, Provider>,
}

#[derive(Default, Deserialize)]
struct Provider {
    base_url: Option<String>,
}

fn read_config(path: &Path) -> Option<Config> {
    const LIMIT: u64 = 1024 * 1024;
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(Config::default()),
        Err(_) => return None,
    };
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > LIMIT {
        return None;
    }
    let mut text = Zeroizing::new(String::new());
    file.take(LIMIT + 1).read_to_string(&mut text).ok()?;
    if text.len() as u64 > LIMIT {
        return None;
    }
    toml::from_str(&text).ok()
}

impl Config {
    fn overlay(&mut self, other: Self) {
        self.model = other.model.or(self.model.take());
        self.model_provider = other.model_provider.or(self.model_provider.take());
        self.openai_base_url = other.openai_base_url.or(self.openai_base_url.take());
        self.oss_provider = other.oss_provider.or(self.oss_provider.take());
        for (key, provider) in other.model_providers {
            if provider.base_url.is_some() {
                self.model_providers.insert(key, provider);
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Launch {
    overrides: Config,
    profile: Option<String>,
    model: Option<String>,
    local: Option<String>,
    oss: bool,
}

pub(super) fn parse(args: &[String]) -> Option<Launch> {
    let mut launch = Launch::default();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let mut value = || {
            inline
                .or_else(|| args.next())
                .filter(|s| !s.is_empty() && !s.starts_with('-'))
        };
        match flag {
            "--" => break,
            "app-server"
            | "exec"
            | "--analytics-default-enabled"
            | "--stdio"
            | "--no-alt-screen"
            | "--full-auto"
            | "--json"
            | "--skip-git-repo-check"
            | "--ephemeral" => (),
            "--listen"
            | "--log-dir"
            | "--startup-client-info"
            | "--enable"
            | "--disable"
            | "--sandbox"
            | "-s"
            | "--ask-for-approval"
            | "-a"
            | "--cd"
            | "-C" => {
                value()?;
            }
            "--oss" => launch.oss = true,
            "--local-provider" if launch.local.is_none() => launch.local = Some(value()?.into()),
            "--model" | "-m" if launch.model.is_none() => launch.model = Some(value()?.into()),
            "--profile" | "-p" if launch.profile.is_none() => {
                launch.profile = Some(value()?.into())
            }
            "--config" | "-c" => {
                let (key, raw) = value()?.split_once('=')?;
                let key = key.trim();
                if !key.starts_with("model_providers.")
                    && !matches!(
                        key,
                        "model"
                            | "model_provider"
                            | "model_providers"
                            | "openai_base_url"
                            | "oss_provider"
                    )
                {
                    continue;
                }
                // Let TOML resolve quoted provider names and dotted paths. Codex also accepts bare strings.
                let raw = raw.trim();
                let config = toml::from_str::<Config>(&format!("{key}={raw}"))
                    .or_else(|_| toml::from_str(&format!("{key}={:?}", raw)))
                    .ok()?;
                launch.overrides.overlay(config);
            }
            _ if arg.starts_with('-') => return None,
            _ if args
                .by_ref()
                .take_while(|v| *v != "--")
                .any(|v| v.starts_with('-')) =>
            {
                return None;
            }
            _ => break,
        }
    }
    Some(launch)
}

pub(super) fn resolve(
    id: &mut Identity,
    get: &impl Fn(&str) -> Option<String>,
    launch: Launch,
) -> Option<&'static str> {
    let home = get("CODEX_HOME")
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .or_else(|| get("HOME").map(|h| PathBuf::from(h).join(".codex")));
    let mut cfg = match &home {
        Some(home) if home.is_absolute() => read_config(&home.join("config.toml"))?,
        Some(_) => return None,
        None => Config::default(),
    };
    if let Some(profile) = launch.profile {
        if !profile
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return None;
        }
        let path = home?.join(format!("{profile}.config.toml"));
        if !path.is_file() {
            return None;
        }
        cfg.overlay(read_config(&path)?);
    }
    let explicit_provider = launch.overrides.model_provider.is_some();
    cfg.overlay(launch.overrides);
    if let Some(model) = launch
        .model
        .or(cfg.model)
        .filter(|s| public_model("codex", s))
    {
        id.model.value = Some(model);
        id.model.source = Source::Inferred;
        id.model_origin = Some(ModelOrigin::Launch);
    }
    let provider = if launch.oss {
        if explicit_provider {
            return None;
        }
        match launch.local.as_deref().or(cfg.oss_provider.as_deref())? {
            name @ ("ollama" | "lmstudio") => name,
            _ => return None,
        }
    } else {
        cfg.model_provider.as_deref().unwrap_or("openai")
    };
    if let Some(url) = cfg
        .model_providers
        .get(provider)
        .and_then(|p| p.base_url.as_deref())
    {
        return endpoint(url);
    }
    match provider {
        "openai" => cfg
            .openai_base_url
            .or_else(|| get("OPENAI_BASE_URL").filter(|s| !s.is_empty()))
            .as_deref()
            .map_or(Some("openai"), endpoint),
        "ollama" => Some("ollama"),
        "lmstudio" => Some("lmstudio"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selected_profile_merges_user_endpoints_below_cli_flags() {
        let home = tempfile::tempdir().unwrap();
        let dir = home.path().join(".codex");
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(
            dir.join("config.toml"),
            "model='gpt-5'\n[model_providers.team]\nbase_url='https://openrouter.ai/api/v1'",
        )
        .unwrap();
        std::fs::write(
            dir.join("work.config.toml"),
            "model='gpt-5.4'\nmodel_provider='team'",
        )
        .unwrap();
        let get = |name: &str| (name == "HOME").then(|| home.path().to_str().unwrap().to_owned());
        for (args, provider, model) in [
            (vec!["--profile", "work"], "openrouter", "gpt-5.4"),
            (
                vec!["-p", "work", "-c", "model_provider=openai", "-m", "gpt-5.5"],
                "openai",
                "gpt-5.5",
            ),
        ] {
            let mut id = crate::identify(&["codex".into()], None, None, None);
            let launch = parse(&args.into_iter().map(String::from).collect::<Vec<_>>()).unwrap();
            assert_eq!(resolve(&mut id, &get, launch), Some(provider));
            assert_eq!(id.model.value.as_deref(), Some(model));
        }
    }
}
