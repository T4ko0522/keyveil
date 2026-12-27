//! Only public names from the allowlists may escape the transient argv buffer.
use super::provider::{Route, endpoint};
use super::{Identity, IdentityField, Source};

pub(super) fn infer(field: &mut IdentityField, value: &str) {
    field.value = Some(value.to_owned());
    field.source = Source::Inferred;
}

pub(super) fn public_model(name: &str, model: &str) -> bool {
    let gpt = matches!(
        model,
        "gpt-6.3-astra"
            | "gpt-6.2"
            | "gpt-6.1-sol"
            | "gpt-6.1-terra"
            | "gpt-6.2-astra"
            | "gpt-6-astra"
            | "gpt-6-luna"
            | "gpt-6-sol"
            | "gpt-5.6-luna"
            | "gpt-5.6-terra"
            | "gpt-5.6-sol"
            | "gpt-5.4-pro"
            | "gpt-5.5-pro"
            | "gpt-5.3-codex-spark"
            | "gpt-5"
            | "gpt-4o"
            | "gpt-4o-mini"
            | "gpt-4.1"
            | "gpt-4.1-mini"
            | "o3"
            | "o4-mini"
            | "gpt-5-mini"
            | "gpt-5-nano"
            | "gpt-5-codex"
            | "gpt-5.1"
            | "gpt-5.1-codex"
            | "gpt-5.1-codex-max"
            | "gpt-5.1-codex-mini"
            | "gpt-5.2"
            | "gpt-5.2-codex"
            | "gpt-5.4-mini"
            | "gpt-5.4-nano"
            | "gpt-5.5"
            | "gpt-5.4"
            | "gpt-5.3-codex"
            | "gpt-6.2-sol"
    );
    let claude = matches!(
        model,
        "claude-sonnet-4"
            | "claude-sonnet-4-5"
            | "claude-sonnet-4-20250514"
            | "claude-sonnet-4-5-20250929"
            | "claude-haiku-4-5-20251001"
            | "claude-opus-4"
            | "claude-opus-4-20250514"
            | "claude-opus-4-1"
            | "claude-opus-4-1-20250805"
            | "claude-opus-4-5"
            | "claude-opus-4-5-20251101"
            | "claude-opus-4-8"
            | "claude-opus-5"
            | "claude-opus-5-5"
            | "claude-fable-5-1"
            | "claude-fable-5-2"
            | "claude-haiku-5-5"
            | "claude-sonnet-5"
            | "claude-sonnet-5-5"
            | "claude-fable-5"
            | "claude-sonnet-4-6"
            | "claude-opus-4-6"
            | "claude-opus-4-7"
            | "claude-haiku-4-5"
    );
    let gemini = matches!(
        model,
        "gemini-2.5-pro"
            | "gemini-2.5-flash"
            | "gemini-2.0-flash"
            | "gemini-2.5-flash-lite"
            | "gemini-3.1-flash-lite-preview"
            | "gemini-3.1-flash-lite"
            | "gemini-3.5-flash"
            | "gemini-4-neon"
            | "gemini-3-flash"
            | "gemini-3-pro"
            | "gemini-3.1-pro"
            | "gemini-3.5-flash-lite"
            | "gemini-3.6-flash"
            | "gemini-3.7-flash"
            | "gemini-3.8-flash"
            | "gemini-4-carbon"
            | "gemini-4-argon"
            | "gemini-4-hydrogen"
            | "gemini-3-pro-preview"
            | "gemini-3-flash-preview"
            | "gemini-3.1-pro-preview"
    );
    match name {
        "codex" => gpt,
        "claude" => {
            claude
                || matches!(
                    model,
                    "opus" | "sonnet" | "haiku" | "opusplan" | "fable" | "sonnet[1m]" | "opus[1m]"
                )
        }
        "gemini" => gemini,
        "antigravity" => {
            gemini
                || matches!(
                    model,
                    "gemini-4-neon-low"
                        | "gemini-4-neon-medium"
                        | "gemini-4-neon-high"
                        | "gemini-4-neon-xhigh"
                        | "gemini-pro-orchestrator"
                        | "Orchestrator (Neon)"
                        | "Orchestrator (Carbon)"
                )
        }
        "cursor" => {
            gpt || claude
                || gemini
                || matches!(
                    model,
                    "composer-1"
                        | "composer-1.5"
                        | "composer-2"
                        | "composer-2.5"
                        | "sonnet-4"
                        | "sonnet-4.5"
                        | "sonnet-4.6"
                        | "opus-4.6"
                        | "opus-4.7"
                )
        }
        "opencode"
            if matches!(
                model,
                "big-pickle"
                    | "deepseek-v4-flash-free"
                    | "deepseek-v4.1-flash-free"
                    | "deepseek-v4.1-flash-fast"
                    | "glm-5-free"
                    | "glm-5.3-flash-free"
                    | "kimi-k2"
                    | "kimi-k2-thinking"
                    | "kimi-k2.5-free"
                    | "kimi-k2.7-code"
                    | "kimi-k2.7-code-highspeed"
                    | "kimi-k3.1-pro-highspeed"
                    | "kimi-k3.1-pro-fast"
                    | "kimi-k3.2-flash"
                    | "kimi-for-coding"
                    | "kimi-for-coding-highspeed"
                    | "hy4"
                    | "hy4-flash"
                    | "hy4-flash-free"
                    | "mimo-v2.6-flash"
                    | "mimo-v2.6-flash-free"
                    | "muse-ember-1.1"
                    | "muse-ember-1.1-free"
                    | "nemotron-3.5-lightning-free"
                    | "nemotron-3.5-super-vl"
                    | "nemotron-3.5-super-vl-free"
                    | "minimax-m3"
                    | "minimax-m3-free"
                    | "minimax-m3.1-flash"
                    | "minimax-m3.1-flash-free"
                    | "minimax-m4"
                    | "qwen3.8-flash"
                    | "qwen3.8-max"
                    | "qwen4-max"
                    | "qwen4-max-free"
                    | "mistral-large-4"
            ) =>
        {
            true
        }
        "pi" | "opencode" => {
            gpt || claude
                || gemini
                || matches!(
                    model,
                    "grok-4"
                        | "grok-code-fast-1"
                        | "mistral-large-latest"
                        | "codestral-latest"
                        | "kimi-k2.5"
                        | "glm-4.7"
                        | "glm-5"
                        | "deepseek-v4-flash"
                        | "deepseek-chat"
                        | "deepseek-reasoner"
                        | "deepseek-v4-pro"
                        | "deepseek-v4.1-flash"
                        | "kimi-k2.6"
                        | "kimi-k3"
                        | "kimi-k3.1-pro"
                        | "glm-5.1"
                        | "glm-5.2"
                        | "glm-5.3"
                        | "grok-4.5"
                        | "grok-4.6"
                        | "grok-4.7"
                )
        }
        _ => false,
    }
}

pub(super) fn apply(id: &mut Identity, name: &str, args: &[String]) -> Route {
    if name == "codex" {
        return super::codex::parse(args).map_or(Route::Explicit(None), |launch| {
            Route::Codex(Box::new(launch))
        });
    }
    let mut models = Vec::new();
    let mut endpoints = Vec::new();
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        // Cursor's print flag is boolean. agy consumes a prompt as its value.
        match (name, flag) {
            ("cursor", "-p" | "--print") if inline.is_none() => continue,
            (
                "antigravity",
                "-p"
                | "--print"
                | "--prompt"
                | "-i"
                | "--prompt-interactive"
                | "--effort"
                | "--mode",
            ) => {
                if inline.is_none() && args.next().is_none() {
                    return Route::Explicit(None);
                }
                continue;
            }
            _ => {}
        }
        let values = match flag {
            "--endpoint" | "-e" if name == "cursor" => &mut endpoints,
            "--model" => &mut models,
            "-m" if name == "gemini" => &mut models,
            "--" => break,
            _ if arg.starts_with('-') => return Route::Explicit(None),
            // A trailing option may override the endpoint. Never parse a prompt as flags.
            _ if matches!(name, "cursor")
                && args
                    .by_ref()
                    .take_while(|a| *a != "--")
                    .any(|a| a.starts_with('-')) =>
            {
                return Route::Explicit(None);
            }
            _ => break,
        };
        let value = inline.or_else(|| args.next()).unwrap_or_default();
        values.push(value);
        if value.is_empty() || value.starts_with('-') {
            return Route::Explicit(None);
        }
    }
    if let [model] = models.as_slice()
        && public_model(name, model)
    {
        infer(&mut id.model, model);
    }
    match endpoints.as_slice() {
        [] => Route::Environment,
        [url] => Route::Explicit(endpoint(url)),
        _ => Route::Explicit(None),
    }
}
