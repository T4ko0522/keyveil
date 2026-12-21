//! Evidence of an auth module in the configured stack, never a prediction of success.
use std::path::Path;

pub(super) fn u2f(root: &Path) -> &'static str {
    match contains_u2f(root, "sudo", &mut 32) {
        Some(true) => "present",
        Some(false) => "absent",
        None => "unknown",
    }
}

// Cap the whole include tree, including cycles. Only inspect module names,
// never open a module's authfile or interpret its options.
fn contains_u2f(root: &Path, service: &str, budget: &mut usize) -> Option<bool> {
    if *budget == 0 || Path::new(service).file_name()?.to_str()? != service {
        return None;
    }
    *budget -= 1;
    let file = super::read_config(&root.join(service)).ok()?;
    let mut result = Some(false);
    for line in file.lines() {
        let mut words = line.split('#').next()?.split_whitespace();
        let Some(kind) = words.next() else {
            continue;
        };
        let include = match kind {
            "@include" => words.next()?,
            "auth" | "-auth" => {
                let control = words.next()?;
                if control.starts_with('[') && !control.ends_with(']') {
                    words.find(|w| w.ends_with(']'))?;
                }
                let module = words.next()?;
                if !matches!(control, "include" | "substack") {
                    if Path::new(module).file_name()? == "pam_u2f.so" {
                        return Some(true);
                    }
                    if module == "\\" {
                        result = None;
                    }
                    continue;
                }
                module
            }
            _ => continue,
        };
        match contains_u2f(root, include, budget) {
            Some(true) => return Some(true),
            None => result = None,
            _ => (),
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn follows_only_auth_includes_and_recognizes_module_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(
            root.join("sudo"),
            "# auth sufficient pam_u2f.so\nsession include other\nauth include system-auth\n",
        )
        .unwrap();
        fs::write(
            root.join("system-auth"),
            "auth required pam_unix.so debug=pam_u2f.so\n",
        )
        .unwrap();
        assert_eq!(u2f(root), "absent");
        fs::write(
            root.join("system-auth"),
            "-auth [success=1 default=ignore] /lib/security/pam_u2f.so cue\n",
        )
        .unwrap();
        assert_eq!(u2f(root), "present");
        fs::write(root.join("system-auth"), "@include sudo\n").unwrap();
        assert_eq!(u2f(root), "unknown");
        fs::write(root.join("system-auth"), "auth substack ../other\n").unwrap();
        assert_eq!(u2f(root), "unknown");
    }
}
