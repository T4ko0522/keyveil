//! Read-only keyboard layout metadata. Call outside the UI thread.
use serde_json::Value;
use std::{io, path::Path};

pub fn current() -> io::Result<Option<String>> {
    if let Some(path) = std::env::var_os("NIRI_SOCKET") {
        return Ok(from_niri(&super::niri(
            Path::new(&path),
            "KeyboardLayouts",
        )?));
    }
    if let Some(path) = std::env::var_os("SWAYSOCK") {
        return Ok(from_sway(&super::sway(Path::new(&path), 100)?));
    }
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        "compositor socket unavailable",
    ))
}
fn from_niri(value: &Value) -> Option<String> {
    let index = usize::try_from(value.get("current_idx")?.as_u64()?).ok()?;
    value
        .get("names")?
        .as_array()?
        .get(index)?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn from_sway(value: &Value) -> Option<String> {
    let mut current: Option<&str> = None;
    for keyboard in value.as_array()?.iter().filter(|v| v["type"] == "keyboard") {
        let name = keyboard
            .get("xkb_active_layout_name")?
            .as_str()
            .filter(|s| !s.is_empty())?;
        if current.is_some_and(|previous| previous != name) {
            return None;
        }
        current = Some(name);
    }
    current.map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn niri_selects_current_layout_and_rejects_unavailable_indices() {
        assert_eq!(
            from_niri(&json!({"names":["English (US)","Japanese"],"current_idx":1})).as_deref(),
            Some("Japanese")
        );
        assert!(from_niri(&json!({"names":["Japanese"],"current_idx":2})).is_none());
        assert!(from_niri(&json!({"names":[],"current_idx":0})).is_none());
    }
    #[test]
    fn sway_requires_unambiguous_keyboard_layout() {
        assert_eq!(from_sway(&json!([{"type":"pointer"},{"type":"keyboard","xkb_active_layout_name":"Japanese"},{"type":"keyboard","xkb_active_layout_name":"Japanese"}])).as_deref(),Some("Japanese"));
        assert!(from_sway(&json!([{"type":"keyboard","xkb_active_layout_name":"Japanese"},{"type":"keyboard","xkb_active_layout_name":"English (US)"}])).is_none());
        assert!(from_sway(&json!([{"type":"pointer"}])).is_none());
    }
}

#[cfg(test)]
mod integration {
    #[test]
    #[ignore = "reads the current compositor keyboard layout"]
    fn current_layout_is_available() {
        assert!(super::current().unwrap().is_some());
        println!("keyboard_layout_available=true");
    }
}
