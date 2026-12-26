use super::{Harness, INVALID};
use serde_json::{Value, json};
use std::io;

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct AppImage {
    pub(super) appimage: String,
}

fn launch(record: &str) -> io::Result<(String, bool)> {
    let (path, appimage) = if record.starts_with('/') {
        (record.to_owned(), false)
    } else {
        (serde_json::from_str::<AppImage>(record)?.appimage, true)
    };
    validate_path(&path)?;
    Ok((path, appimage))
}

pub(super) fn validate(record: &str) -> io::Result<()> {
    launch(record).map(|_| ())
}

pub(super) fn validate_path(executable: &str) -> io::Result<()> {
    if !executable.starts_with('/') || executable.chars().any(char::is_control) {
        return Err(INVALID.into());
    }
    Ok(())
}

pub(super) fn hook(executable: &str, harness: Harness) -> io::Result<Value> {
    let (executable, appimage) = launch(executable)?;
    let executable = if executable
        .bytes()
        .all(|b| b"/._+-".contains(&b) || b.is_ascii_alphanumeric())
    {
        executable.to_owned()
    } else {
        format!("'{}'", executable.replace('\'', "'\"'\"'"))
    };
    Ok(
        json!({"matcher":"Bash","hooks":[{"type":"command","command":format!("{}{executable} pre-tool-use {}", if appimage { "APPIMAGE_EXTRACT_AND_RUN=1 " } else { "" }, harness.name())}]}),
    )
}

pub(super) fn plugin(executable: &str, harness: Harness) -> io::Result<Vec<u8>> {
    let (executable, appimage) = launch(executable)?;
    let literal = serde_json::to_string(&executable)?
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029");
    let template = if harness == Harness::Pi {
        include_str!("../../../../integrations/pi/pre-tool-use.js")
    } else {
        include_str!("../../../../integrations/opencode/pre-tool-use.js")
    };
    // Modify only the fixed template, before inserting any path supplied by the caller.
    let source = if appimage {
        let (before, after) = template.split_once("stdio:").ok_or(INVALID)?;
        format!("{before}env: {{ ...process.env, APPIMAGE_EXTRACT_AND_RUN: \"1\" }}, stdio:{after}")
    } else {
        template.to_owned()
    };
    Ok(source
        .replace("\"__KEYVEIL_EXECUTABLE__\"", &literal)
        .into_bytes())
}
