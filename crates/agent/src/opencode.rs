//! OpenCode routing configuration. Credentials and session stores are never consulted.
use crate::{
    Identity,
    context::{self, Context},
    options::{infer, public_model},
};
use serde_json::Value;
use std::path::Path;

// Preserve string bytes while removing JSONC comments and trailing commas.
fn jsonc(text: &str) -> Option<Value> {
    let mut bytes = zeroize::Zeroizing::new(text.as_bytes().to_vec());
    let mut i = 0;
    let mut quoted = false;
    while i < bytes.len() {
        if quoted {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                quoted = false;
            }
        } else if bytes[i] == b'"' {
            quoted = true;
        } else if bytes[i..].starts_with(b"//") {
            while i < bytes.len() && bytes[i] != b'\n' {
                bytes[i] = b' ';
                i += 1;
            }
            continue;
        } else if bytes[i..].starts_with(b"/*") {
            bytes[i] = b' ';
            bytes[i + 1] = b' ';
            i += 2;
            while i + 1 < bytes.len() && !bytes[i..].starts_with(b"*/") {
                bytes[i] = b' ';
                i += 1;
            }
            if i + 1 >= bytes.len() {
                return None;
            }
            bytes[i] = b' ';
            bytes[i + 1] = b' ';
            i += 2;
            continue;
        }
        i += 1;
    }
    i = 0;
    quoted = false;
    while i < bytes.len() {
        if quoted {
            if bytes[i] == b'\\' {
                i += 2;
                continue;
            }
            if bytes[i] == b'"' {
                quoted = false;
            }
        } else if bytes[i] == b'"' {
            quoted = true;
        } else if bytes[i] == b','
            && bytes[i + 1..]
                .iter()
                .find(|c| !c.is_ascii_whitespace())
                .is_some_and(|c| matches!(c, b'}' | b']'))
        {
            bytes[i] = b' ';
        }
        i += 1;
    }
    serde_json::from_slice(&bytes).ok()
}
fn merge(base: &mut Value, value: Value) {
    if let (Some(base), Some(value)) = (base.as_object_mut(), value.as_object()) {
        for (key, value) in value {
            if value.is_object() {
                merge(
                    base.entry(key).or_insert_with(|| serde_json::json!({})),
                    value.clone(),
                );
            } else {
                base.insert(key.clone(), value.clone());
            }
        }
    }
}
fn load(config: &mut Value, path: &Path) -> Result<(), ()> {
    if let Some(text) = context::read(path)? {
        let value = jsonc(&text).filter(Value::is_object).ok_or(())?;
        merge(config, value);
    }
    Ok(())
}
fn pair(config: &mut Value, dir: &Path) -> Result<(), ()> {
    for file in ["opencode.json", "opencode.jsonc"] {
        load(config, &dir.join(file))?;
    }
    Ok(())
}
fn config(ctx: &Context<'_>) -> Result<Value, ()> {
    let mut config = serde_json::json!({});
    if let Some(home) = ctx.home() {
        let dir = ctx
            .get("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(|| home.join(".config"))
            .join("opencode");
        for file in ["config.json", "opencode.json", "opencode.jsonc"] {
            load(&mut config, &dir.join(file))?;
        }
    }
    if let Some(path) = ctx.get("OPENCODE_CONFIG") {
        let path = std::path::PathBuf::from(path);
        let path = if path.is_absolute() {
            path
        } else {
            ctx.cwd.ok_or(())?.join(path)
        };
        load(&mut config, &path)?;
    }
    if !matches!(
        ctx.get("OPENCODE_DISABLE_PROJECT_CONFIG").as_deref(),
        Some("true" | "1")
    ) && let Some(cwd) = ctx.cwd
    {
        let mut dirs = Vec::new();
        for dir in cwd.ancestors() {
            dirs.push(dir);
            if dir.join(".git").exists() {
                break;
            }
        }
        dirs.reverse();
        for dir in &dirs {
            pair(&mut config, dir)?;
        }
        for dir in dirs {
            pair(&mut config, &dir.join(".opencode"))?;
        }
    }
    if let Some(dir) = ctx.get("OPENCODE_CONFIG_DIR") {
        pair(&mut config, Path::new(&dir))?;
    }
    if let Some(text) = ctx.get("OPENCODE_CONFIG_CONTENT") {
        merge(
            &mut config,
            jsonc(&text).filter(Value::is_object).ok_or(())?,
        );
    }
    pair(&mut config, Path::new("/etc/opencode"))?;
    Ok(config)
}
pub(super) fn resolve(id: &mut Identity, args: &[String], ctx: &Context<'_>) {
    if let Some(session) = ctx.get("OPENCODE_SESSION_ID").filter(|v| !v.is_empty())
        && ctx.get("KEYVEIL_OPENCODE_SESSION").as_ref() == Some(&session)
        && ctx
            .get("KEYVEIL_OPENCODE_CALL")
            .is_some_and(|v| !v.is_empty())
        && let (Some(provider), Some(model)) = (
            ctx.get("KEYVEIL_OPENCODE_PROVIDER"),
            ctx.get("KEYVEIL_OPENCODE_MODEL"),
        )
    {
        return selection(id, &provider, &model, ctx);
    }
    if id.harness.source != crate::Source::Detected {
        return;
    }
    let Ok(config) = config(ctx) else {
        return;
    };
    let mut models = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if arg == "run" {
            continue;
        }
        if arg == "--" {
            break;
        }
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        match flag {
            "-m" | "--model" => {
                let Some(value) = inline.or_else(|| args.next()) else {
                    return;
                };
                if value.is_empty() || value.starts_with('-') {
                    return;
                }
                models.push(value);
            }
            "--standalone" | "--auto" | "--print-logs" | "--continue" | "-c" => {}
            "--log-level" | "--agent" | "--session" | "-s" | "--title" | "--variant"
            | "--format" | "--file" | "-f" => {
                if inline.is_none() && args.next().is_none() {
                    return;
                }
            }
            _ if arg.starts_with('-') => return,
            _ => break,
        }
    }
    let configured = &config["model"];
    let selection = match models.as_slice() {
        [] if configured.is_object() => configured["providerID"]
            .as_str()
            .zip(configured["model"].as_str()),
        [] => configured.as_str().and_then(|s| s.split_once('/')),
        [s] => s.split_once('/'),
        _ => None,
    };
    if let Some((provider, model)) = selection {
        apply_selection(id, provider, model, &config);
    }
}

fn selection(id: &mut Identity, provider: &str, model: &str, ctx: &Context<'_>) {
    if let Ok(config) = config(ctx) {
        apply_selection(id, provider, model, &config);
    }
}

fn apply_selection(id: &mut Identity, provider: &str, model: &str, config: &Value) {
    let model = match model.split_once('#') {
        Some((_, variant)) if variant.is_empty() || variant.contains('#') => return,
        Some((name, _)) => name,
        None => model,
    };
    if model.is_empty() || provider.is_empty() {
        return;
    }
    let builtin = match provider {
        "openai" | "anthropic" | "google" | "openrouter" | "azure" | "deepseek" | "ollama"
        | "lmstudio" | "opencode" | "github-copilot" | "xai" | "groq" | "mistral" | "cerebras"
        | "togetherai" | "vercel-ai-gateway" | "moonshotai" | "zai" | "xiaomi" | "minimax"
        | "nvidia" | "alibaba" => Some(provider),
        "moonshotai-cn" | "kimi-code-plan-global" | "kimi-code-plan-cn" => Some("moonshotai"),
        "zai-coding-plan" | "zhipuai" | "zhipuai-coding-plan" => Some("zai"),
        "xiaomi-token-plan-sgp" | "xiaomi-token-plan-ams" | "xiaomi-token-plan-cn" => {
            Some("xiaomi")
        }
        "minimax-cn" | "minimax-coding-plan" | "minimax-cn-coding-plan" => Some("minimax"),
        "alibaba-cn"
        | "alibaba-coding-plan"
        | "alibaba-coding-plan-cn"
        | "alibaba-token-plan"
        | "alibaba-token-plan-cn" => Some("alibaba"),
        "tencent-tokenhub"
        | "tencent-coding-plan"
        | "tencent-token-plan"
        | "tencent-token-plan-intl" => Some("tencent"),
        "opencode-go" => Some("opencode"),
        "amazon-bedrock" => Some("bedrock"),
        "google-vertex" => Some("vertex"),
        _ => None,
    };
    let settings = config["providers"]
        .get(provider)
        .unwrap_or(&config["provider"][provider]);
    let entry = &settings["models"][model];
    let url = entry["settings"]
        .get("baseURL")
        .or_else(|| entry["options"].get("baseURL"))
        .or_else(|| settings["settings"].get("baseURL"))
        .or_else(|| settings["options"].get("baseURL"));
    let service = match url {
        Some(url) => url.as_str().and_then(crate::provider::endpoint),
        None => builtin,
    };
    if let Some(service) = service {
        infer(&mut id.provider, service)
    } else if builtin.is_none() {
        return;
    }
    let model = match entry.get("modelID").or_else(|| entry.get("id")) {
        Some(Value::String(id)) => id.as_str(),
        Some(_) => return,
        None => model,
    };
    let public = match model.split_once('/') {
        Some((
            "anthropic" | "openai" | "google" | "deepseek" | "moonshotai" | "z-ai" | "xiaomi"
            | "minimax" | "qwen" | "tencent" | "meta" | "nvidia" | "x-ai" | "mistralai",
            sub,
        )) if provider == "openrouter" => sub,
        _ => model,
    };
    if public_model("opencode", public) {
        infer(&mut id.model, model)
    }
}
