//! Pi routing metadata only; credentials and session content are never interpreted.
use crate::{
    Identity,
    context::Context,
    options::{infer, public_model},
};
use serde_json::Value;
use std::path::{Path, PathBuf};

fn json(path: &Path) -> Result<Value, ()> {
    match crate::context::read(path)? {
        Some(text) => serde_json::from_str(&text).map_err(|_| ()),
        None => Ok(Value::Null),
    }
}
fn service(name: &str) -> Option<&str> {
    match name {
        "openai-codex" => Some("openai"),
        "google-vertex" => Some("vertex"),
        "amazon-bedrock" => Some("bedrock"),
        "openai" | "anthropic" | "google" | "azure" | "openrouter" | "deepseek"
        | "github-copilot" | "xai" | "groq" | "mistral" | "vercel-ai-gateway" => Some(name),
        _ => None,
    }
}
fn path(value: &str, ctx: &Context<'_>) -> Option<PathBuf> {
    if value == "~" {
        return ctx.home();
    }
    if let Some(rest) = value.strip_prefix("~/") {
        return Some(ctx.home()?.join(rest));
    }
    let path = PathBuf::from(value);
    if path.is_absolute() {
        Some(path)
    } else {
        Some(ctx.cwd?.join(path))
    }
}

pub(super) fn resolve(id: &mut Identity, args: &[String], ctx: &Context<'_>) {
    let session = ctx.get("PI_SESSION_ID").filter(|s| !s.is_empty());
    let active = session.and_then(|_| Some((ctx.get("PI_PROVIDER")?, ctx.get("PI_MODEL")?)));
    if active.is_none() && id.harness.source != crate::Source::Detected {
        return;
    }
    let mut provider = None;
    let mut model = None;
    let mut agent_dir = None;
    let session_active = active.is_some();
    let active_args: &[String] = if session_active { &[] } else { args };
    let mut iter = active_args.iter();
    while let Some(arg) = iter.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b)));
        match flag {
            "--" => break,
            "--provider" | "--model" | "--agent-dir" => {
                let Some(value) = inline.or_else(|| iter.next().map(String::as_str)) else {
                    return;
                };
                if value.is_empty() || value.starts_with('-') {
                    return;
                }
                match flag {
                    "--provider" => {
                        if provider.is_some() {
                            return;
                        }
                        provider = Some(value.to_owned());
                    }
                    "--model" => {
                        if model.is_some() {
                            return;
                        }
                        model = Some(value.to_owned());
                    }
                    _ => agent_dir = Some(value.to_owned()),
                }
            }
            "--mode"
            | "--thinking"
            | "--api-key"
            | "--system-prompt"
            | "--append-system-prompt"
            | "--session-dir"
            | "--name"
            | "-n"
            | "--tools"
            | "--models"
            | "--extension"
            | "-e"
            | "--skill"
            | "--prompt-template"
            | "--theme" => {
                if inline.is_none() && iter.next().is_none() {
                    return;
                }
            }
            "--continue" | "-c" | "--resume" | "-r" | "--session" | "--session-id" | "--fork" => {
                return;
            } // saved session selection cannot be established without reading conversations
            "--no-session"
            | "--print"
            | "-p"
            | "--no-tools"
            | "--no-extensions"
            | "--no-skills"
            | "--no-prompt-templates"
            | "--no-themes"
            | "--verbose" => {}
            _ if arg.starts_with('-') => return,
            _ => {}
        }
    }
    let dir = agent_dir.or_else(|| ctx.get("PI_CODING_AGENT_DIR"));
    let dir = match dir {
        Some(value) => path(&value, ctx),
        None => ctx.home().map(|p| p.join(".pi/agent")),
    };
    if let Some((p, m)) = active {
        provider = Some(p);
        model = Some(m);
    } else if model.is_none() {
        let global = match dir
            .as_ref()
            .map(|p| json(&p.join("settings.json")))
            .transpose()
        {
            Ok(v) => v.unwrap_or(Value::Null),
            Err(()) => return,
        };
        let local = match ctx
            .cwd
            .map(|p| json(&p.join(".pi/settings.json")))
            .transpose()
        {
            Ok(v) => v.unwrap_or(Value::Null),
            Err(()) => return,
        };
        let setting = |name: &str| {
            local
                .get(name)
                .or_else(|| global.get(name))
                .and_then(Value::as_str)
                .map(str::to_owned)
        };
        provider = provider.or_else(|| setting("defaultProvider"));
        model = setting("defaultModel");
    }
    let model = model.as_deref().map(|value| match value.rsplit_once(':') {
        Some((base, "off" | "minimal" | "low" | "medium" | "high" | "xhigh" | "max")) => base,
        _ => value,
    });
    let (provider, model) = match (provider.as_deref(), model) {
        (None, Some(value)) => match value.split_once('/') {
            Some((p, m)) => (Some(p), Some(m)),
            None => (None, Some(value)),
        },
        pair => pair,
    };
    let apply_model = |id: &mut Identity| {
        let Some(model) = model else { return };
        let public = match model.split_once('/') {
            Some(("anthropic" | "openai" | "google" | "deepseek", sub))
                if provider == Some("openrouter") =>
            {
                sub
            }
            _ => model,
        };
        if public_model("pi", public) {
            infer(&mut id.model, model);
        }
    };
    let configs = match dir
        .as_ref()
        .map(|p| json(&p.join("models.json")))
        .transpose()
    {
        Ok(v) => v.unwrap_or(Value::Null),
        Err(()) => {
            if session_active {
                apply_model(id);
            }
            return;
        }
    };
    if let Some(provider) = provider {
        let Some(selected_model) = model else {
            return;
        };
        if selected_model.contains('/') && provider != "openrouter" {
            return;
        }
        let config = &configs["providers"][provider];
        if service(provider).is_none() && config.is_null() {
            return;
        }
        let per_model = model.and_then(|m| {
            config["models"]
                .as_array()?
                .iter()
                .find(|v| v["id"].as_str() == Some(m))
        });
        let override_url = model.and_then(|m| config["modelOverrides"][m].get("baseUrl"));
        let url = override_url
            .or_else(|| per_model.and_then(|v| v.get("baseUrl")))
            .or_else(|| config.get("baseUrl"));
        let selected = match url {
            Some(v) => v.as_str().and_then(crate::provider::endpoint),
            None => service(provider),
        };
        if let Some(selected) = selected {
            infer(&mut id.provider, selected);
        }
    }
    apply_model(id);
}
