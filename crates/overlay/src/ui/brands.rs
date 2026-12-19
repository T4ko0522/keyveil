use crate::SourceLabel;
use rune::{El, Icon, el, icon, row, text};

// Lobe Icons 1.107.0, MIT. Each SVG uses a 24-unit viewBox.
macro_rules! logo {
    ($name:literal) => {
        &Icon {
            name: $name,
            view: 24.,
            body: include_str!(concat!("../../assets/lobe/", $name, ".svg")),
        }
    };
}

fn harness_logo(name: &str) -> Option<&'static Icon> {
    Some(match name.to_ascii_lowercase().as_str() {
        "codex" => logo!("codex"),
        "claude" | "claude code" | "claude-code" => logo!("claudecode"),
        "gemini" | "gemini-cli" | "gemini cli" => logo!("geminicli"),
        "opencode" => logo!("opencode"),
        _ => return None,
    })
}

fn provider_logo(name: &str) -> Option<&'static Icon> {
    Some(match name.to_ascii_lowercase().as_str() {
        "openai" => logo!("openai"),
        "anthropic" => logo!("anthropic"),
        "google" => logo!("google"),
        "ollama" => logo!("ollama"),
        "lmstudio" | "lm studio" => logo!("lmstudio"),
        "openrouter" => logo!("openrouter"),
        "azure" => logo!("azure"),
        "deepseek" => logo!("deepseek"),
        _ => return None,
    })
}

fn source(label: &SourceLabel, logo: Option<&'static Icon>, key: &'static str) -> El {
    let mark = match logo {
        Some(logo) => icon(logo, 21.).key(logo.name),
        None => el().size(21., 21.).center().child(text("?")),
    };
    let mut item = row().items_center().gap(4.).child(
        el().key(format!("{key}-icon"))
            .label(format!("{}{}", label.prefix, label.name))
            .child(mark),
    );
    if !label.prefix.is_empty() {
        item = item.child(text(label.prefix.trim_end()).key(format!("{key}-source")));
    }
    item
}

pub(super) fn logos(harness: &SourceLabel, provider: &SourceLabel) -> El {
    row()
        .items_center()
        .gap(8.)
        .child(source(harness, harness_logo(&harness.name), "harness"))
        .child(source(provider, provider_logo(&provider.name), "provider"))
}
