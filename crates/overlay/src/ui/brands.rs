use crate::SourceLabel;
use rune::{Color, El, Icon, el, icon, row, text};

macro_rules! logo {
    ($source:ident, $name:literal) => {{
        static MARK: Icon = Icon::svg(
            $name,
            include_str!(concat!(
                "../../assets/",
                stringify!($source),
                "/",
                $name,
                ".svg"
            )),
        );
        &MARK
    }};
}

fn harness_logo(name: &str) -> Option<&'static Icon> {
    Some(match name.to_ascii_lowercase().as_str() {
        "codex" => logo!(lobe, "codex"),
        "claude" | "claude code" | "claude-code" => logo!(lobe, "claudecode"),
        "gemini" | "gemini-cli" | "gemini cli" => logo!(vendor, "geminicli"),
        "opencode" => logo!(vendor, "opencode"),
        "antigravity" => logo!(lobe, "antigravity"),
        "cursor" => logo!(lobe, "cursor"),
        "pi" => logo!(lobe, "pi"),
        "t3code" => logo!(vendor, "t3code"),
        _ => return None,
    })
}

fn provider_logo(name: &str) -> Option<&'static Icon> {
    Some(match name.to_ascii_lowercase().as_str() {
        "openai" => logo!(lobe, "openai"),
        "opencode" | "opencode-go" => logo!(vendor, "opencode"),
        "vertex" | "anthropic-google-cloud" => logo!(vendor, "google"),
        "cursor" => logo!(lobe, "cursor"),
        "anthropic" => logo!(lobe, "anthropic"),
        "google" => logo!(vendor, "google"),
        "ollama" => logo!(lobe, "ollama"),
        "lmstudio" | "lm studio" => logo!(vendor, "lmstudio"),
        "openrouter" => logo!(vendor, "openrouter"),
        "azure" => logo!(lobe, "azure"),
        "deepseek" => logo!(lobe, "deepseek"),
        "kimi" | "moonshot" | "moonshotai" => logo!(lobe, "kimi-color"),
        "glm" | "zai" | "zhipuai" => logo!(lobe, "zai"),
        "xiaomi" | "mimo" => logo!(lobe, "xiaomimimo"),
        "tencent" | "hunyuan" => logo!(lobe, "hunyuan-color"),
        "meta" => logo!(lobe, "meta-color"),
        "nvidia" => logo!(lobe, "nvidia-color"),
        "minimax" => logo!(lobe, "minimax-color"),
        "qwen" | "alibaba" => logo!(lobe, "qwen-color"),
        "mistral" => logo!(lobe, "mistral-color"),
        "xai" => logo!(lobe, "xai"),
        _ => return None,
    })
}

fn service_logo(provider: &str, model: &str) -> Option<&'static Icon> {
    if !provider.eq_ignore_ascii_case("opencode") && !provider.eq_ignore_ascii_case("opencode-go") {
        return provider_logo(provider);
    }
    // The API service remains the source label, even when its model has a known brand.
    let model = model.to_ascii_lowercase();
    let family = model.split(['-', ' ']).next().unwrap_or_default();
    provider_logo(match family {
        "gpt" | "o3" | "o4" => "openai",
        "claude" => "anthropic",
        "gemini" => "google",
        "grok" => "xai",
        "hy3" | "hy4" | "hy4.1" => "tencent",
        "muse" => "meta",
        "nemotron" => "nvidia",
        "qwen3" | "qwen3.5" | "qwen3.6" | "qwen3.7" | "qwen3.8" | "qwen4" => "qwen",
        "deepseek" | "kimi" | "mimo" | "glm" | "minimax" | "mistral" => family,
        _ => provider,
    })
}

fn source(
    label: &SourceLabel,
    logo: Option<&'static Icon>,
    key: &'static str,
    font: rune::TextStyle,
) -> El {
    let mark = match logo {
        Some(logo) => icon(logo, 21.).color(Color::WHITE).key(logo.name),
        None => el().size(21., 21.).center().child(text("?").font(font)),
    };
    let mut item = row().items_center().gap(4.).child(
        el().key(format!("{key}-icon"))
            .label(format!("{}{}", label.prefix, label.name))
            .child(mark),
    );
    if !label.prefix.is_empty() {
        item = item.child(
            text(label.prefix.trim_end())
                .font(font)
                .key(format!("{key}-source")),
        );
    }
    item
}

pub(super) fn logos(
    harness: &SourceLabel,
    provider: &SourceLabel,
    model: &str,
    font: rune::TextStyle,
) -> El {
    row()
        .items_center()
        .gap(8.)
        .child(source(
            harness,
            harness_logo(&harness.name),
            "harness",
            font,
        ))
        .child(source(
            provider,
            service_logo(&provider.name, model),
            "provider",
            font,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opencode_shows_the_model_brand() {
        for (model, expected) in [
            ("deepseek-v4.1-flash-free", "deepseek"),
            ("kimi-k2.5-free", "kimi-color"),
            ("hy4-flash-free", "hunyuan-color"),
            ("mimo-v2.6-flash-free", "xiaomimimo"),
            ("muse-ember-1.1-free", "meta-color"),
            ("nemotron-3.5-lightning-free", "nvidia-color"),
            ("nemotron-3.5-super-vl-free", "nvidia-color"),
            ("big-pickle", "opencode"),
            ("iceman-free", "opencode"),
            ("", "opencode"),
        ] {
            assert_eq!(
                service_logo("OpenCode", model).unwrap().name,
                expected,
                "{model}"
            );
        }
        assert_eq!(
            service_logo("opencode-go", "Kimi-K3").unwrap().name,
            "kimi-color"
        );
        assert_eq!(
            service_logo("openrouter", "kimi-k3").unwrap().name,
            "openrouter"
        );
        assert!(service_logo("?", "kimi-k3").is_none());
    }

    #[test]
    fn pi_and_t3code_have_distinct_marks() {
        for name in ["pi", "t3code"] {
            assert_eq!(harness_logo(name).unwrap().name, name);
        }
    }

    #[test]
    fn additional_cli_harnesses_have_distinct_marks() {
        assert_eq!(provider_logo("OpenCode").unwrap().name, "opencode");
        assert_eq!(provider_logo("Cursor").unwrap().name, "cursor");
        for (name, expected) in [("Antigravity", "antigravity"), ("Cursor", "cursor")] {
            assert_eq!(harness_logo(name).unwrap().name, expected);
        }
        assert!(
            !harness_logo("antigravity")
                .unwrap()
                .body
                .contains("currentColor")
        );
    }

    #[test]
    fn fixed_palette_marks_do_not_inherit_the_scene_color() {
        for name in ["Codex", "Claude Code", "Gemini CLI", "OpenCode"] {
            assert!(
                !harness_logo(name).unwrap().body.contains("currentColor"),
                "{name}"
            );
        }
        for name in ["Google", "LM Studio", "DeepSeek", "Azure", "OpenRouter"] {
            assert!(
                !provider_logo(name).unwrap().body.contains("currentColor"),
                "{name}"
            );
        }
    }
}
