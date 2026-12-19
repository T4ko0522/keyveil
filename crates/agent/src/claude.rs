//! Claude routing settings are transient hints. Only public identity fields escape.
use crate::{
    Identity,
    context::{self, Context},
    options::{infer, public_model},
    provider::endpoint,
};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Default, Deserialize)]
struct Settings {
    model: Option<String>,
    #[serde(default, deserialize_with = "routing_env")]
    env: BTreeMap<String, String>,
}

fn routing_env<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, String>, D::Error> {
    struct Routing;
    impl<'de> serde::de::Visitor<'de> for Routing {
        type Value = BTreeMap<String, String>;
        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an environment object")
        }
        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some(key) = map.next_key::<String>()? {
                if matches!(
                    key.as_str(),
                    "ANTHROPIC_MODEL"
                        | "ANTHROPIC_BASE_URL"
                        | "CLAUDE_CODE_USE_BEDROCK"
                        | "CLAUDE_CODE_USE_VERTEX"
                        | "CLAUDE_CODE_USE_FOUNDRY"
                        | "CLAUDE_CODE_USE_ANTHROPIC_AWS"
                        | "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD"
                        | "CLAUDE_CODE_USE_MANTLE"
                        | "ANTHROPIC_BEDROCK_BASE_URL"
                        | "ANTHROPIC_VERTEX_BASE_URL"
                        | "ANTHROPIC_FOUNDRY_BASE_URL"
                        | "ANTHROPIC_AWS_BASE_URL"
                        | "ANTHROPIC_GOOGLE_CLOUD_BASE_URL"
                        | "ANTHROPIC_BEDROCK_MANTLE_BASE_URL"
                ) {
                    out.insert(key, map.next_value::<String>()?);
                } else {
                    map.next_value::<serde::de::IgnoredAny>()?;
                }
            }
            Ok(out)
        }
    }
    deserializer.deserialize_map(Routing)
}
impl Settings {
    fn merge(&mut self, other: Self) {
        if other.model.is_some() {
            self.model = other.model;
        }
        self.env.extend(other.env);
    }
}
#[derive(Default)]
struct Launch {
    model: Option<String>,
    settings: Option<String>,
    sources: Option<String>,
}
fn launch(args: &[String]) -> Option<Launch> {
    let mut out = Launch::default();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        match key {
            "--" => break,
            "--model" | "--settings" | "--settings-sources" => {
                let value = inline.or_else(|| args.next())?;
                let target = match key {
                    "--model" => &mut out.model,
                    "--settings" => &mut out.settings,
                    _ => &mut out.sources,
                };
                if target.is_some() {
                    return None;
                }
                *target = Some(value.into());
            }
            "--print"
            | "-p"
            | "--dangerously-skip-permissions"
            | "--verbose"
            | "--continue"
            | "-c" => (),
            "--output-format" | "--input-format" | "--permission-mode" | "--resume" | "-r"
            | "--agent" | "--effort" | "--allowedTools" | "--disallowedTools" => {
                inline.or_else(|| args.next())?;
            }
            _ if arg.starts_with('-') => return None,
            _ => {
                if args.take_while(|v| *v != "--").any(|v| v.starts_with('-')) {
                    return None;
                }
                break;
            }
        }
    }
    Some(out)
}
fn parse(text: &str) -> Option<Settings> {
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}
fn load(path: &Path) -> Option<Settings> {
    match context::read(path).ok()? {
        Some(text) => parse(&text),
        None => Some(Settings::default()),
    }
}
fn config_dir(ctx: &Context<'_>) -> Option<PathBuf> {
    ctx.get("CLAUDE_CONFIG_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| ctx.home().map(|p| p.join(".claude")))
}
fn settings(ctx: &Context<'_>, args: &Launch) -> Option<(Settings, Settings)> {
    let mut result = Settings::default();
    let sources = args
        .sources
        .as_deref()
        .unwrap_or("user,project,local")
        .split(',')
        .collect::<Vec<_>>();
    if sources
        .iter()
        .any(|s| !matches!(*s, "" | "user" | "project" | "local"))
    {
        return None;
    }
    if sources.contains(&"user")
        && let Some(dir) = config_dir(ctx)
    {
        if !dir.is_absolute() {
            return None;
        }
        result.merge(load(&dir.join("settings.json"))?);
    }
    if let Some(cwd) = ctx.cwd {
        let root = cwd
            .ancestors()
            .find(|p| p.join(".git").exists())
            .unwrap_or(cwd);
        if sources.contains(&"project") {
            result.merge(load(&root.join(".claude/settings.json"))?);
        }
        if sources.contains(&"local") {
            if root != cwd {
                result.merge(load(&cwd.join(".claude/settings.local.json"))?);
            }
            result.merge(load(&root.join(".claude/settings.local.json"))?);
        }
    }
    if let Some(raw) = args.settings.as_deref() {
        let extra = if raw.trim_start().starts_with('{') {
            parse(raw)?
        } else {
            let path = PathBuf::from(raw);
            let path = if path.is_absolute() {
                path
            } else {
                ctx.cwd?.join(path)
            };
            // An explicitly selected settings file must exist.
            parse(&context::read(&path).ok()??)?
        };
        result.merge(extra);
    }
    let mut managed = load(Path::new("/etc/claude-code/managed-settings.json"))?;
    let mut fragments = match std::fs::read_dir("/etc/claude-code/managed-settings.d") {
        Ok(entries) => entries
            .map(|entry| entry.map(|e| e.path()))
            .collect::<Result<Vec<_>, _>>()
            .ok()?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(_) => return None,
    };
    fragments.sort();
    for path in fragments {
        if path.extension().is_some_and(|ext| ext == "json")
            && path
                .file_name()
                .is_some_and(|name| !name.to_string_lossy().starts_with('.'))
        {
            managed.merge(load(&path)?);
        }
    }
    result.env.extend(managed.env.clone());
    Some((result, managed))
}
fn route(get: impl Fn(&str) -> Option<String>, detected: bool) -> Option<&'static str> {
    let mut selected = None;
    let mut base = "ANTHROPIC_BASE_URL";
    for (key, service, url) in [
        (
            "CLAUDE_CODE_USE_BEDROCK",
            "bedrock",
            "ANTHROPIC_BEDROCK_BASE_URL",
        ),
        (
            "CLAUDE_CODE_USE_VERTEX",
            "vertex",
            "ANTHROPIC_VERTEX_BASE_URL",
        ),
        (
            "CLAUDE_CODE_USE_FOUNDRY",
            "azure",
            "ANTHROPIC_FOUNDRY_BASE_URL",
        ),
        (
            "CLAUDE_CODE_USE_ANTHROPIC_AWS",
            "anthropic-aws",
            "ANTHROPIC_AWS_BASE_URL",
        ),
        (
            "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
            "anthropic-google-cloud",
            "ANTHROPIC_GOOGLE_CLOUD_BASE_URL",
        ),
    ] {
        match get(key).as_deref() {
            Some("1" | "true") if selected.is_none() => {
                selected = Some(service);
                base = url;
            }
            None | Some("" | "false" | "0") => (),
            _ => return None,
        }
    }
    if selected == Some("bedrock")
        && matches!(get("CLAUDE_CODE_USE_MANTLE").as_deref(), Some("1" | "true"))
    {
        base = "ANTHROPIC_BEDROCK_MANTLE_BASE_URL";
    }
    if selected.is_some() && get("ANTHROPIC_BASE_URL").is_some_and(|v| !v.is_empty()) {
        return None;
    }
    match get(base).as_deref() {
        None | Some("") => selected.or(detected.then_some("anthropic")),
        Some(url) => endpoint(url),
    }
}
pub(super) fn resolve(id: &mut Identity, args: &[String], ctx: &Context<'_>) {
    let Some(args) = launch(args) else { return };
    let Some((settings, managed)) = settings(ctx, &args) else {
        return;
    };
    let get = |key: &str| settings.env.get(key).cloned().or_else(|| ctx.get(key));
    if let Some(provider) = route(get, id.harness.source == crate::Source::Detected) {
        infer(&mut id.provider, provider);
    }
    let model = managed
        .model
        .or(args.model)
        .or_else(|| get("ANTHROPIC_MODEL"))
        .or(settings.model);
    if let Some(model) = model.filter(|m| public_model("claude", m)) {
        infer(&mut id.model, &model);
    }
}
