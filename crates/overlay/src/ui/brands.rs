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
        "opencode" => logo!(vendor, "opencode"),
        "vertex" | "anthropic-google-cloud" => logo!(vendor, "google"),
        "cursor" => logo!(lobe, "cursor"),
        "anthropic" => logo!(lobe, "anthropic"),
        "google" => logo!(vendor, "google"),
        "ollama" => logo!(lobe, "ollama"),
        "lmstudio" | "lm studio" => logo!(vendor, "lmstudio"),
        "openrouter" => logo!(vendor, "openrouter"),
        "azure" => logo!(lobe, "azure"),
        "deepseek" => logo!(lobe, "deepseek"),
        _ => return None,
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
        None if key == "provider" && label.prefix.is_empty() => text(label.name.clone()).font(font),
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

pub(super) fn logos(harness: &SourceLabel, provider: &SourceLabel, font: rune::TextStyle) -> El {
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
            provider_logo(&provider.name),
            "provider",
            font,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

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
