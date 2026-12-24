use keyveil_agent::preview::PackageChange;

pub(crate) fn parse(output: &str) -> Option<Vec<PackageChange>> {
    if output
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\x1b'))
    {
        return None;
    }
    let mut names = std::collections::HashSet::new();
    output
        .lines()
        .map(|text| {
            let change = line(text)?;
            names.insert(change.name.clone()).then_some(change)
        })
        .collect()
}

fn token(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b))
}

fn versions(text: &str) -> Option<Vec<String>> {
    if text == "∅" {
        Some(Vec::new())
    } else {
        let mut seen = std::collections::HashSet::new();
        text.split(", ")
            .map(|part| {
                ((part == "ε" || token(part)) && seen.insert(part)).then(|| part.to_owned())
            })
            .collect()
    }
}

fn delta(text: &str) -> Option<String> {
    // Nix 2.35 emits these two color pairs even through a pipe with NO_COLOR.
    // Parse their exact grammar here. No terminal codes may reach the overlay.
    let (sign, magnitude) = if let Some(red) = text.strip_prefix("\x1b[31;1m") {
        ('+', red.strip_suffix("\x1b[0m")?)
    } else if let Some(green) = text.strip_prefix("\x1b[32;1m-") {
        ('-', green.strip_suffix("\x1b[0m")?)
    } else {
        (text.chars().next()?, text.strip_prefix(['+', '-'])?)
    };
    let (number, unit) = magnitude.split_once(' ')?;
    if !matches!(unit, "B" | "KiB" | "MiB" | "GiB" | "TiB" | "PiB" | "EiB") {
        return None;
    }
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    let valid = match number.split_once('.') {
        Some((whole, fraction)) => digits(whole) && digits(fraction),
        None => digits(number),
    };
    valid.then(|| format!("{sign}{magnitude}"))
}

fn line(text: &str) -> Option<PackageChange> {
    let (name, change) = text.split_once(": ")?;
    if !token(name) {
        return None;
    }
    let (before, after, size) = match change.split_once(" → ") {
        Some((before, after)) => {
            let (after, size) = match after.rsplit_once(", ") {
                Some((after, size)) if size.starts_with(['+', '-', '\x1b']) => {
                    (after, Some(delta(size)?))
                }
                _ => (after, None),
            };
            let before = versions(before)?;
            let after = versions(after)?;
            if before.iter().any(|version| after.contains(version))
                || (before.is_empty() && after.is_empty())
            {
                return None;
            }
            (before, after, size)
        }
        None => (vec![], vec![], Some(delta(change)?)),
    };
    Some(PackageChange {
        name: name.into(),
        before,
        after,
        size,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_nix_size_colors_and_removes_control_sequences() {
        let changes =
            parse("package: 1 → 2, \x1b[31;1m5.0 MiB\x1b[0m\nold: \x1b[32;1m-1.6 GiB\x1b[0m\n")
                .unwrap();
        assert_eq!(changes[0].size.as_deref(), Some("+5.0 MiB"));
        assert_eq!(changes[1].size.as_deref(), Some("-1.6 GiB"));
        assert!(parse("pkg: \x1b[31;1m-1.0 KiB\x1b[0m").is_none());
        assert!(parse("pkg: \x1b[31;1m3.0 KiB\x1b[2J").is_none());
    }

    #[test]
    fn rejects_the_whole_output_if_any_line_is_invalid() {
        for invalid in [
            "\n",
            "garbage",
            "pkg: ",
            "pkg: 1 → ",
            "pkg: ∅ → ∅",
            "pkg: 1 → 2\r",
            "pkg: \u{1b}[32m1 → 2",
            "pkg: 1\t → 2",
            "pkg: 1 → 2, 13.9 KiB",
            "pkg: +wat KiB",
            "pkg: +1.2.3 KiB",
            "pkg: +1.0 KB",
            "pkg: +1.0 KiB extra",
            "pkg: 1, ∅ → 2",
            "pkg: 1 → 2 → 3",
            "pkg: 1 → 2\npkg: 1 → 3",
            "bad name: 1 → 2",
            "pkg: 1, 1 → 2",
            "pkg: 1 → 1",
            "pkg: 1, 2 → 2, 3",
        ] {
            assert!(
                parse(&format!("valid: 1 → 2\n{invalid}")).is_none(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn retains_multiple_versions_unversioned_packages_and_size_only_changes() {
        let changes =
            parse("libfoo: 1.2, 1.3 → 1.4, 1.5\nconfig: ε → ∅, -8.0 KiB\nbluez-qt: +12.6 KiB\n")
                .unwrap();
        assert_eq!(changes[0].before, ["1.2", "1.3"]);
        assert_eq!(changes[0].after, ["1.4", "1.5"]);
        assert_eq!(changes[1].before, ["ε"]);
        assert!(changes[1].after.is_empty());
        assert_eq!(changes[1].size.as_deref(), Some("-8.0 KiB"));
        assert_eq!(
            changes[2],
            PackageChange {
                name: "bluez-qt".into(),
                before: vec![],
                after: vec![],
                size: Some("+12.6 KiB".into()),
            }
        );
        assert_eq!(parse(""), Some(vec![]));
    }

    #[test]
    fn reads_nix_version_changes_and_additions() {
        assert_eq!(
            parse("dolphin: 20.08.1 → 20.08.2, +13.9 KiB\nneovim: ∅ → 0.11\n"),
            Some(vec![
                PackageChange {
                    name: "dolphin".into(),
                    before: vec!["20.08.1".into()],
                    after: vec!["20.08.2".into()],
                    size: Some("+13.9 KiB".into()),
                },
                PackageChange {
                    name: "neovim".into(),
                    before: vec![],
                    after: vec!["0.11".into()],
                    size: None,
                },
            ])
        );
    }
}
