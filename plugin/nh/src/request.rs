use std::path::Path;

pub(crate) struct Activation<'a> {
    pub json: &'a str,
    pub system: &'a Path,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Request<'a> {
    log_level: &'a str,
    #[serde(borrow)]
    op: Op<'a>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
enum Op<'a> {
    #[serde(borrow)]
    NixosActivate(Switch<'a>),
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Switch<'a> {
    action: &'a str,
    switch_to_configuration: &'a str,
    system: &'a str,
    continue_on_activation_failure: bool,
    install_bootloader: bool,
    systemd_run: bool,
    nix_args: Vec<&'a str>,
}

pub(crate) fn parse<'a>(args: &'a [String], nh: &Path) -> Option<Activation<'a>> {
    if args.len() > 24
        || args.iter().map(String::len).sum::<usize>() > 65536
        || args.iter().any(|s| s.chars().any(char::is_control))
        || args.first()? != "env"
    {
        return None;
    }
    let mut index = 1;
    let mut seen = std::collections::HashSet::new();
    while let Some((key, value)) = args.get(index)?.split_once('=') {
        if !seen.insert(key) || !allowed_env(key, value) {
            return None;
        }
        index += 1;
    }
    worker(&args[index..], nh)
}

pub(crate) fn worker<'a>(args: &'a [String], nh: &Path) -> Option<Activation<'a>> {
    let [program, command, json] = args else {
        return None;
    };
    if json.len() > 65536 || json.chars().any(char::is_control) {
        return None;
    }
    if program.as_str() != nh.to_str()? || !nh.is_absolute() || command != "__privileged" {
        return None;
    }
    let request: Request<'_> = serde_json::from_str(json).ok()?;
    let Op::NixosActivate(switch) = request.op;
    if !matches!(
        request.log_level,
        "off" | "error" | "warn" | "info" | "debug" | "trace"
    ) || switch.action != "Switch"
        || switch.continue_on_activation_failure
        || switch.install_bootloader
        || !switch.systemd_run
        || !switch.nix_args.is_empty()
        || !system_path(switch.system)
        || switch.switch_to_configuration
            != format!("{}/bin/switch-to-configuration", switch.system)
    {
        return None;
    }
    Some(Activation {
        json,
        system: Path::new(switch.system),
    })
}

fn allowed_env(key: &str, value: &str) -> bool {
    match key {
        // These are replaced by the distributor's environment when executing.
        "PATH" => {
            !value.is_empty()
                && value
                    .split(':')
                    .all(|s| s.starts_with('/') && !s.split('/').any(|p| p == ".."))
        }
        "USER" => {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"_-".contains(&b))
        }
        "LOCALE_ARCHIVE" => {
            value.is_empty() || (value.starts_with('/') && !value.split('/').any(|p| p == ".."))
        }
        // The worker receives an already-built closure and performs no evaluation.
        "NIX_PATH" => true,
        // nh forwards these even after building. The fixed worker uses the
        // validated JSON, so the plugin discards these build-time preferences.
        "NH_FLAKE"
        | "NH_OS_FLAKE"
        | "NH_HOME_FLAKE"
        | "NH_DARWIN_FLAKE"
        | "NH_FILE"
        | "NH_ATTRP"
        | "NH_ROM"
        | "NH_NOM"
        | "NH_ROM_LOG"
        | "NH_ASK"
        | "NH_PRESERVE_ENV"
        | "NH_SHOW_ACTIVATION_LOGS" => true,
        "NH_ELEVATION_STRATEGY" => value.strip_prefix("program:").is_some_and(|path| {
            path.starts_with('/')
                && !path.split('/').any(|part| part == "..")
                && Path::new(path)
                    .file_name()
                    .is_some_and(|name| name == "keyveil-nh")
        }),
        "NIXOS_NO_CHECK"
        | "NIXOS_INSTALL_BOOTLOADER"
        | "NIX_CONFIG"
        | "NIX_REMOTE"
        | "NIX_SSL_CERT_FILE"
        | "NIX_USER_CONF_FILES"
        | "NIX_SSHOPTS"
        | "HOME_MANAGER_BACKUP_EXT" => value.is_empty(),
        _ => false,
    }
}

fn system_path(path: &str) -> bool {
    let Some(name) = path.strip_prefix("/nix/store/") else {
        return false;
    };
    let Some((hash, name)) = name.split_once('-') else {
        return false;
    };
    hash.len() == 32
        && hash
            .bytes()
            .all(|b| b"0123456789abcdfghijklmnpqrsvwxyz".contains(&b))
        && name.strip_prefix("nixos-system-").is_some_and(|suffix| {
            !suffix.is_empty()
                && suffix
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"+-._?=".contains(&b))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const NH: &str = "/nix/store/00000000000000000000000000000000-nh-4.5.2/bin/nh";
    const SYSTEM: &str = "/nix/store/11111111111111111111111111111111-nixos-system-desktop-27.05";

    fn args() -> Vec<String> {
        vec![
            "env".into(),
            "PATH=/run/current-system/sw/bin".into(),
            "USER=test".into(),
            NH.into(),
            "__privileged".into(),
            format!(
                r#"{{"log_level":"info","op":{{"NixosActivate":{{"action":"Switch","switch_to_configuration":"{SYSTEM}/bin/switch-to-configuration","system":"{SYSTEM}","continue_on_activation_failure":false,"install_bootloader":false,"systemd_run":true,"nix_args":[]}}}}}}"#
            ),
        ]
    }

    #[test]
    fn accepts_the_local_switch_request_from_the_selected_nh() {
        let args = args();
        let result = parse(&args, Path::new(NH)).unwrap();
        assert_eq!(result.system, Path::new(SYSTEM));
        assert_eq!(result.json, args.last().unwrap());
    }

    #[test]
    fn rejects_other_workers_actions_flags_and_extra_fields() {
        for (field, value) in [
            ("action", serde_json::json!("Boot")),
            ("continue_on_activation_failure", serde_json::json!(true)),
            ("install_bootloader", serde_json::json!(true)),
            ("systemd_run", serde_json::json!(false)),
            ("nix_args", serde_json::json!(["--store", "ssh://example"])),
            ("unknown", serde_json::json!(false)),
        ] {
            let mut args = args();
            let mut request: serde_json::Value =
                serde_json::from_str(args.last().unwrap()).unwrap();
            request["op"]["NixosActivate"][field] = value;
            *args.last_mut().unwrap() = serde_json::to_string(&request).unwrap();
            assert!(parse(&args, Path::new(NH)).is_none(), "{field}");
        }
        for (from, to) in [
            ("NixosActivate", "NixosRollback"),
            ("__privileged", "os"),
            ("info", "arbitrary"),
            (
                "\"log_level\":\"info\"",
                "\"log_level\":\"info\",\"log_level\":\"info\"",
            ),
            (
                "\"action\":\"Switch\"",
                "\"action\":\"Switch\",\"action\":\"Switch\"",
            ),
        ] {
            let changed = args()
                .iter()
                .map(|s| s.replace(from, to))
                .collect::<Vec<_>>();
            assert!(parse(&changed, Path::new(NH)).is_none(), "{from}");
        }
        assert!(parse(&args(), Path::new("/different/nh")).is_none());
    }

    #[test]
    fn rejects_paths_outside_a_single_nixos_store_output() {
        for system in [
            "/tmp/nixos-system-desktop",
            "/nix/store/short-nixos-system-desktop",
            "/nix/store/eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee-nixos-system-desktop",
            "/nix/store/11111111111111111111111111111111-nixos-system-",
            "/nix/store/11111111111111111111111111111111-nixos-system-desktop/../other",
            "/nix/store/11111111111111111111111111111111-nixos-system-desktop/specialisation/a",
            "/nix/store/11111111111111111111111111111111-other",
        ] {
            let changed = args()
                .iter()
                .map(|s| s.replace(SYSTEM, system))
                .collect::<Vec<_>>();
            assert!(parse(&changed, Path::new(NH)).is_none(), "{system}");
        }
        let mut args = args();
        let mut json: serde_json::Value = serde_json::from_str(args.last().unwrap()).unwrap();
        json["op"]["NixosActivate"]["switch_to_configuration"] = "/tmp/activate".into();
        *args.last_mut().unwrap() = json.to_string();
        assert!(parse(&args, Path::new(NH)).is_none());
    }

    #[test]
    fn accepts_discarded_standard_environment_and_rejects_semantic_overrides() {
        for value in [
            "LOCALE_ARCHIVE=/run/current-system/sw/lib/locale/locale-archive",
            "NIX_PATH=nixpkgs=/nix/var/nix/profiles/per-user/root/channels/nixos",
            "NIX_CONFIG=",
        ] {
            let mut args = args();
            args.insert(1, value.into());
            assert!(parse(&args, Path::new(NH)).is_some(), "{value}");
        }
        for value in [
            "PATH=relative:/usr/bin",
            "PATH=/usr/bin::/bin",
            "USER=root\n",
            "NIXOS_NO_CHECK=1",
            "NIXOS_INSTALL_BOOTLOADER=1",
            "NIX_CONFIG=extra-experimental-features = impure-derivations",
            "NIX_REMOTE=ssh://other",
            "NIX_USER_CONF_FILES=/tmp/config",
            "NH_ELEVATION_STRATEGY=auto",
            "NH_ELEVATION_STRATEGY=program:/tmp/other",
            "NH_ELEVATION_STRATEGY=program:/tmp/../keyveil-nh",
            "NH_NO_VALIDATE=1",
            "NH_NO_SYSTEMD_RUN=1",
            "NH_CONTINUE_ON_ACTIVATION_FAILURE=1",
            "NH_SUDOOPTS=--preserve-env",
            "NH_UNKNOWN_NEW_PROTOCOL=1",
            "LD_PRELOAD=/tmp/library",
            "USER=other",
            "--ignore-environment",
        ] {
            let mut args = args();
            args.insert(1, value.into());
            assert!(parse(&args, Path::new(NH)).is_none(), "{value}");
        }
    }

    #[test]
    fn validates_bare_worker_with_the_same_contract() {
        let args = args();
        let result = worker(&args[3..], Path::new(NH)).unwrap();
        assert_eq!(result.system, Path::new(SYSTEM));
        assert!(worker(&args, Path::new(NH)).is_none());
        let mut extra = args[3..].to_vec();
        extra.push("--unexpected".into());
        assert!(worker(&extra, Path::new(NH)).is_none());
    }

    #[test]
    fn accepts_known_nh_build_environment_without_forwarding_it() {
        let mut args = args();
        for value in [
            "NH_ELEVATION_STRATEGY=program:/opt/bin/keyveil-nh",
            "NH_FLAKE=/home/test/config",
            "NH_OS_FLAKE=github:test/config",
            "NH_ASK=true",
            "NH_PRESERVE_ENV=1",
            "NH_ROM=false",
        ] {
            args.insert(1, value.into());
        }
        assert!(parse(&args, Path::new(NH)).is_some());
    }
}
