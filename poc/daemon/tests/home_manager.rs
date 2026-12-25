use std::process::Command;

#[test]
#[ignore = "evaluates the optional SSH plugin without activating it"]
fn ssh_plugin_uses_the_selected_package_and_preserves_session_settings() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix").current_dir(repo).args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 custom = pkgs.runCommand "keyveil-custom" {} "mkdir -p $out";
 evaluate = enable: ssh: generic: replacement:
 let c = (project.inputs.home-manager.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  targets.genericLinux.enable = generic;
  services.keyveil = {
   inherit enable;
   plugins.ssh = pkgs.lib.optionalAttrs (ssh != null) { enable = ssh; };
  } // pkgs.lib.optionalAttrs replacement { package = custom; };
  home.sessionVariables = {
   SSH_ASKPASS = "/existing/ssh-askpass";
   SSH_ASKPASS_REQUIRE = "prefer";
  };
 } ]; }).config;
 in {
  plugins = builtins.map (p: { name = p.pname; priority = p.meta.priority or 5; })
   (builtins.filter (p: (p.pname or "") == "keyveil-plugin-ssh") c.home.packages);
  target = c.services.keyveil.plugins.ssh.package.KEYVEIL_SSH_WRAPPER;
  original = c.services.keyveil.plugins.ssh.package.KEYVEIL_SSH_PROGRAM;
  package = toString c.services.keyveil.package;
  askpass = c.home.sessionVariables.SSH_ASKPASS;
  require = c.home.sessionVariables.SSH_ASKPASS_REQUIRE;
  assertions = builtins.all (a: a.assertion) c.assertions;
 };
in {
 disabled = evaluate false true false false;
 default = evaluate true null false false;
 enabled = evaluate true true false false;
 generic = evaluate true true true false;
 custom = evaluate true true false true;
 defaultPackage = toString project.packages.${builtins.currentSystem}.default;
 linuxPackage = toString project.packages.${builtins.currentSystem}.linux;
 customPackage = toString custom;
 original = "${pkgs.openssh}/bin/ssh";
 package = toString project.packages.${builtins.currentSystem}.keyveil-plugin-ssh;
 check = toString project.checks.${builtins.currentSystem}.keyveil-plugin-ssh;
}
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["package"], value["check"]);
    for case in ["disabled", "default"] {
        assert_eq!(value[case]["plugins"], serde_json::json!([]));
    }
    for (case, package) in [
        ("enabled", "defaultPackage"),
        ("generic", "linuxPackage"),
        ("custom", "customPackage"),
    ] {
        assert_eq!(
            value[case]["plugins"],
            serde_json::json!([{"name": "keyveil-plugin-ssh", "priority": -10}])
        );
        assert_eq!(value[case]["package"], value[package]);
    }
    for case in ["disabled", "default", "enabled", "generic", "custom"] {
        assert_eq!(
            value[case]["target"],
            format!(
                "{}/bin/keyveil-ssh",
                value[case]["package"].as_str().unwrap()
            )
        );
        assert_eq!(value[case]["original"], value["original"]);
        assert_eq!(value[case]["askpass"], "/existing/ssh-askpass");
        assert_eq!(value[case]["require"], "prefer");
        assert_eq!(value[case]["assertions"], true);
    }
}

#[test]
#[ignore = "generates config.toml from the real Home Manager module without activating it"]
fn settings_generate_config_toml_only_when_enabled_and_nonempty() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
  project = builtins.getFlake ("git+file://" + toString ./.);
  pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
  configFile = modules: (project.inputs.home-manager.lib.homeManagerConfiguration {
    inherit pkgs;
    modules = [
      project.homeManagerModules.default
      {
        home.username = "keyveil-eval";
        home.homeDirectory = "/tmp/keyveil-eval";
        home.stateVersion = "26.05";
      }
    ] ++ modules;
  }).config.xdg.configFile."keyveil/config.toml" or null;
  readConfig = modules: builtins.fromTOML (builtins.readFile (configFile modules).source);
  enabled = { services.keyveil.enable = true; };
  existing = { xdg.configFile."keyveil/config.toml".text = "[overlay]\noutput = \"DP-2\""; };
  host = { services.keyveil.settings.overlay.output = "DP-1"; };
  common = {
    services.keyveil.settings.touch = {
      openpgp_detector = true;
      waiting_file = "/run/user/1000/pam-u2f-authpending";
    };
  };
in {
  merged = readConfig [ enabled common host ];
  preserved = readConfig [ enabled existing ];
  disabled = configFile [ host ] != null;
  omitted = configFile [ enabled ] != null;
  empty = configFile [ enabled { services.keyveil.settings = { }; } ] != null;
}
"#;
    let output = Command::new("nix")
        .current_dir(repo)
        .args(["eval", "--json", "--impure", "--expr", expression])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        result["merged"],
        serde_json::json!({
            "overlay": { "output": "DP-1" },
            "touch": {
                "openpgp_detector": true,
                "waiting_file": "/run/user/1000/pam-u2f-authpending"
            }
        })
    );
    for case in ["disabled", "omitted", "empty"] {
        assert_eq!(result[case], false, "{case}");
    }
    assert_eq!(result["preserved"]["overlay"]["output"], "DP-2");
}

#[test]
#[ignore = "evaluates the optional PIV and PKCS#11 plugin without activating it"]
fn pkcs11_plugin_is_opt_in_and_composes_with_other_plugins() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix").current_dir(repo).args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = enable: pkcs11: others:
 let c = (project.inputs.home-manager.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  services.keyveil = {
   inherit enable;
   plugins.pkcs11 = pkgs.lib.optionalAttrs (pkcs11 != null) { enable = pkcs11; };
   plugins.age.enable = others;
   plugins.nh.enable = others;
  };
  home.sessionVariables = {
   SSH_ASKPASS = "/existing/ssh-askpass";
   PINENTRY_PROGRAM = "/existing/pinentry";
   NH_ELEVATION_STRATEGY = "sudo";
  };
 } ]; }).config;
 in {
  plugins = builtins.map (p: { name = p.pname; path = toString p; priority = p.meta.priority or 5; })
   (builtins.filter (p: pkgs.lib.hasPrefix "keyveil-plugin-" (p.pname or "")) c.home.packages);
  askpass = c.home.sessionVariables.SSH_ASKPASS;
  pinentry = c.home.sessionVariables.PINENTRY_PROGRAM;
  elevation = c.home.sessionVariables.NH_ELEVATION_STRATEGY;
  git = c.programs.git.enable;
  gpg = c.programs.gpg.enable;
  agent = c.services.gpg-agent.enable;
  assertions = builtins.all (a: a.assertion) c.assertions;
 };
in {
 package = toString project.packages.${builtins.currentSystem}.keyveil-plugin-pkcs11;
 check = toString project.checks.${builtins.currentSystem}.keyveil-plugin-pkcs11;
 disabled = evaluate false true true;
 default = evaluate true null false;
 enabled = evaluate true true false;
 combined = evaluate true true true;
 others = evaluate true false true;
}
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["package"], value["check"]);
    let plugin = serde_json::json!({
        "name": "keyveil-plugin-pkcs11", "path": value["package"], "priority": -10
    });
    for name in ["disabled", "default"] {
        assert_eq!(value[name]["plugins"], serde_json::json!([]));
    }
    assert_eq!(
        value["enabled"]["plugins"],
        serde_json::json!([plugin.clone()])
    );
    let combined = value["combined"]["plugins"].as_array().unwrap();
    assert_eq!(combined.len(), 3);
    assert!(combined.contains(&plugin));
    for name in ["keyveil-plugin-age", "keyveil-plugin-nh"] {
        assert!(combined.iter().any(|p| p["name"] == name));
    }
    let others = value["others"]["plugins"].as_array().unwrap();
    assert_eq!(others.len(), 2);
    assert!(!others.contains(&plugin));
    for name in ["disabled", "default", "enabled", "combined", "others"] {
        assert_eq!(value[name]["askpass"], "/existing/ssh-askpass");
        assert_eq!(value[name]["pinentry"], "/existing/pinentry");
        assert_eq!(value[name]["elevation"], "sudo");
        for key in ["git", "gpg", "agent"] {
            assert_eq!(value[name][key], false);
        }
        assert_eq!(value[name]["assertions"], true);
    }
}

#[test]
#[ignore = "evaluates the optional age plugin without activating it"]
fn age_plugin_is_opt_in_and_preserves_other_credentials() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix").current_dir(repo).args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = enable: age: nh:
 let c = (project.inputs.home-manager.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  services.keyveil = { inherit enable; plugins.age.enable = age; plugins.nh.enable = nh; };
  home.sessionVariables.PINENTRY_PROGRAM = "/existing/pinentry";
  home.sessionVariables.NH_ELEVATION_STRATEGY = "sudo";
 } ]; }).config;
 in {
  plugins = builtins.map (p: { name = p.pname; path = toString p; priority = p.meta.priority or 5; })
   (builtins.filter (p: pkgs.lib.hasPrefix "keyveil-plugin-" (p.pname or "")) c.home.packages);
  pinentry = c.home.sessionVariables.PINENTRY_PROGRAM;
  elevation = c.home.sessionVariables.NH_ELEVATION_STRATEGY;
  git = c.programs.git.enable;
  gpg = c.programs.gpg.enable;
  agent = c.services.gpg-agent.enable;
  assertions = builtins.all (a: a.assertion) c.assertions;
 };
in {
 agePackage = toString project.packages.${builtins.currentSystem}.keyveil-plugin-age;
 nhPackage = toString project.packages.${builtins.currentSystem}.keyveil-plugin-nh;
 disabled = evaluate false true true;
 default = evaluate true false false;
 age = evaluate true true false;
 nh = evaluate true false true;
 both = evaluate true true true;
}
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let age = serde_json::json!({
        "name": "keyveil-plugin-age", "path": value["agePackage"], "priority": -10
    });
    let nh = serde_json::json!({
        "name": "keyveil-plugin-nh", "path": value["nhPackage"], "priority": -10
    });
    for name in ["disabled", "default"] {
        assert_eq!(value[name]["plugins"], serde_json::json!([]));
    }
    assert_eq!(value["age"]["plugins"], serde_json::json!([age.clone()]));
    assert_eq!(value["nh"]["plugins"], serde_json::json!([nh.clone()]));
    let both = value["both"]["plugins"].as_array().unwrap();
    assert_eq!(both.len(), 2);
    assert!(both.contains(&age) && both.contains(&nh));
    for name in ["disabled", "default", "age", "nh", "both"] {
        assert_eq!(value[name]["pinentry"], "/existing/pinentry");
        assert_eq!(value[name]["elevation"], "sudo");
        for key in ["git", "gpg", "agent"] {
            assert_eq!(value[name][key], false);
        }
        assert_eq!(value[name]["assertions"], true);
    }
}

#[test]
#[ignore = "evaluates the optional nh plugin without activating it"]
fn nh_plugin_is_opt_in_and_preserves_the_elevation_environment() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix").current_dir(repo).args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = enable: plugin:
 let c = (project.inputs.home-manager.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  programs.nh.enable = true;
  services.keyveil = { inherit enable; plugins.nh.enable = plugin; };
  home.sessionVariables.NH_ELEVATION_STRATEGY = "sudo";
 } ]; }).config;
 in {
  plugins = builtins.map (p: { path = toString p; priority = p.meta.priority or 5; })
   (builtins.filter (p: (p.pname or "") == "keyveil-plugin-nh") c.home.packages);
  elevation = c.home.sessionVariables.NH_ELEVATION_STRATEGY;
  assertions = builtins.all (a: a.assertion) c.assertions;
 };
in {
 package = toString (pkgs.lib.hiPrio project.packages.${builtins.currentSystem}.keyveil-plugin-nh);
 disabled = evaluate false true;
 default = evaluate true false;
 enabled = evaluate true true;
}
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for name in ["disabled", "default"] {
        assert_eq!(value[name]["plugins"], serde_json::json!([]));
    }
    assert_eq!(
        value["enabled"]["plugins"],
        serde_json::json!([{
            "path": value["package"], "priority": -10
        }])
    );
    for name in ["disabled", "default", "enabled"] {
        assert_eq!(value[name]["elevation"], "sudo");
        assert_eq!(value[name]["assertions"], true);
    }
}

#[test]
#[ignore = "evaluates Home Manager package selection without activating it"]
fn generic_linux_selects_host_compatible_package() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix")
        .current_dir(repo)
        .args(["eval", "--json", "--impure", "--expr", r#"
let
 hm = project.inputs.home-manager;
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = generic: (hm.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
   home.username = "keyveil-eval";
   home.homeDirectory = "/tmp/keyveil-eval";
   home.stateVersion = "26.05";
   targets.genericLinux.enable = generic;
   services.keyveil.enable = true;
 } ]; }).config.services.keyveil.package.drvPath;
in {
 generic = evaluate true == project.packages.${builtins.currentSystem}.linux.drvPath;
 nixos = evaluate false == project.packages.${builtins.currentSystem}.default.drvPath;
}
"#])
        .output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["generic"], true);
    assert_eq!(result["nixos"], true);
}
#[test]
#[ignore = "evaluates the real Home Manager flake without activating it"]
fn home_manager_service_and_skill_are_independent() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
 hm = project.inputs.home-manager;
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 keyveil = project.packages.${builtins.currentSystem}.default;
 evaluate = enable: installSkill:
 let c = (hm.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  xdg.enable = true;
  services.keyveil = { inherit enable installSkill; gitSigning = true; pinentry = true; sshAskpass = true; };
 } ]; }).config;
 in {
 packagePresent = builtins.elem keyveil c.home.packages;
 git = if c.programs.git.enable then (pkgs.lib.last c.programs.git.includes).contents.gpg.openpgp.program else null;
 pinentry = if c.programs.gpg.enable && c.services.gpg-agent.enable then
   pkgs.lib.getExe' c.services.gpg-agent.pinentry.package c.services.gpg-agent.pinentry.program else null;
 askpass = c.home.sessionVariables.SSH_ASKPASS or null;
 service = c.xdg.configFile."systemd/user/keyveild.service".source or null;
 wants = c.xdg.configFile."systemd/user/graphical-session.target.wants/keyveild.service".source or null;
 skill = c.xdg.dataFile."keyveil/skills/keyveil-sudo/SKILL.md".source or null;
 assertionsPassed = builtins.all (a: a.assertion) c.assertions;
 };
in {
 packagePath = toString keyveil;
 disabled = evaluate false false;
 disabledWithSkill = evaluate false true;
 enabled = evaluate true false;
 withSkill = evaluate true true;
}
"#;
    let output = Command::new("nix")
        .current_dir(repo)
        .args(["eval", "--json", "--impure", "--expr", expression])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let package = result["packagePath"].as_str().unwrap();
    assert!(package.starts_with("/nix/store/"));
    for name in ["disabled", "disabledWithSkill"] {
        let disabled = &result[name];
        assert_eq!(disabled["packagePresent"], false);
        for key in ["git", "pinentry", "askpass"] {
            assert!(disabled[key].is_null());
        }
        assert!(disabled["service"].is_null() && disabled["skill"].is_null());
        assert!(disabled["wants"].is_null());
    }
    for name in ["enabled", "withSkill"] {
        let case = &result[name];
        assert_eq!(case["packagePresent"], true);
        assert_eq!(case["git"], format!("{package}/bin/keyveil-gpg"));
        assert_eq!(case["pinentry"], format!("{package}/bin/keyveil-pinentry"));
        assert_eq!(
            case["askpass"],
            format!("{package}/bin/keyveil-ssh-askpass")
        );
        for key in ["service", "wants"] {
            assert_eq!(
                case[key],
                format!("{package}/lib/systemd/user/keyveild.service")
            );
        }
    }
    assert!(result["enabled"]["skill"].is_null());
    assert_eq!(
        result["withSkill"]["skill"],
        format!("{package}/share/keyveil/skills/keyveil-sudo/SKILL.md")
    );
    for name in ["disabled", "disabledWithSkill", "enabled", "withSkill"] {
        assert_eq!(result[name]["assertionsPassed"], true);
    }
}

#[test]
#[ignore = "evaluates the real Home Manager flake without activating it"]
fn desktop_askpass_integrations_are_opt_in_and_independent() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
 hm = project.inputs.home-manager;
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = enable: gitAskpass: sudoAskpass: existing:
 let c = (hm.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  services.keyveil = { inherit enable gitAskpass sudoAskpass; };
  home.sessionVariables = pkgs.lib.optionalAttrs existing {
   GIT_ASKPASS = "/existing/git-askpass";
   SUDO_ASKPASS = "/existing/sudo-askpass";
  };
 } ]; }).config;
 in {
  git = c.home.sessionVariables.GIT_ASKPASS or null;
  sudo = c.home.sessionVariables.SUDO_ASKPASS or null;
  ssh = c.home.sessionVariables.SSH_ASKPASS or null;
  gitEnabled = c.programs.git.enable;
  gpgEnabled = c.programs.gpg.enable;
  agentEnabled = c.services.gpg-agent.enable;
  assertionsPassed = builtins.all (a: a.assertion) c.assertions;
 };
 bools = [ false true ];
in {
 packagePath = toString project.packages.${builtins.currentSystem}.default;
 cases = builtins.concatMap (enable: builtins.concatMap (git: builtins.map (sudo: {
  inherit enable git sudo;
  result = evaluate enable git sudo false;
 }) bools) bools) bools;
 preserved = evaluate true false false true;
 disabledPreserved = evaluate false true true true;
}
"#;
    let output = Command::new("nix")
        .current_dir(repo)
        .args(["eval", "--json", "--impure", "--expr", expression])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let package = result["packagePath"].as_str().unwrap();
    for case in result["cases"].as_array().unwrap() {
        for (key, binary) in [
            ("git", "keyveil-git-askpass"),
            ("sudo", "keyveil-sudo-askpass"),
        ] {
            let expected = if case["enable"] == true && case[key] == true {
                serde_json::Value::String(format!("{package}/bin/{binary}"))
            } else {
                serde_json::Value::Null
            };
            assert_eq!(case["result"][key], expected, "{case}");
        }
        assert!(case["result"]["ssh"].is_null());
        for key in ["gitEnabled", "gpgEnabled", "agentEnabled"] {
            assert_eq!(case["result"][key], false, "{case}");
        }
        assert_eq!(case["result"]["assertionsPassed"], true);
    }
    for name in ["preserved", "disabledPreserved"] {
        assert_eq!(result[name]["git"], "/existing/git-askpass");
        assert_eq!(result[name]["sudo"], "/existing/sudo-askpass");
    }
}

#[test]
#[ignore = "evaluates the real Home Manager module without activating it"]
fn credential_integrations_can_be_disabled_individually() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
 hm = project.inputs.home-manager;
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = gitSigning: pinentry: sshAskpass:
 let c = (hm.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  services.keyveil = { enable = true; inherit gitSigning pinentry sshAskpass; };
  programs.git.enable = true;
  programs.git.settings.gpg.program = "/existing/gpg";
  programs.git.settings.gpg.format = "ssh";
  services.gpg-agent = pkgs.lib.mkIf (!pinentry) {
   enable = true;
   pinentry.package = pkgs.pinentry-qt;
  };
  home.sessionVariables = pkgs.lib.optionalAttrs (!sshAskpass) {
   SSH_ASKPASS = "/existing/ssh-askpass";
   SSH_ASKPASS_REQUIRE = "force";
  };
 } ]; }).config;
 in {
  git = map (i: i.contents.gpg.openpgp.program or null) c.programs.git.includes;
  gitSsh = map (i: i.contents.gpg.ssh.program or null) c.programs.git.includes;
  existingGit = c.programs.git.settings.gpg.program;
  format = c.programs.git.settings.gpg.format;
  pinentry = pkgs.lib.getExe' c.services.gpg-agent.pinentry.package c.services.gpg-agent.pinentry.program;
  ssh = c.home.sessionVariables.SSH_ASKPASS;
  require = c.home.sessionVariables.SSH_ASKPASS_REQUIRE;
  service = c.xdg.configFile."systemd/user/keyveild.service".source;
 };
in {
 packagePath = toString project.packages.${builtins.currentSystem}.default;
 cases = builtins.concatMap (gitSigning: builtins.concatMap (pinentry: map (sshAskpass: {
  inherit gitSigning pinentry sshAskpass;
  result = evaluate gitSigning pinentry sshAskpass;
 }) [false true]) [false true]) [false true];
}
"#;
    let output = Command::new("nix")
        .current_dir(repo)
        .args(["eval", "--json", "--impure", "--expr", expression])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let package = result["packagePath"].as_str().unwrap();
    for case in result["cases"].as_array().unwrap() {
        let state = &case["result"];
        assert_eq!(state["existingGit"], "/existing/gpg");
        assert_eq!(state["format"], "ssh");
        let includes = state["git"].as_array().unwrap();
        assert_eq!(
            includes.contains(&format!("{package}/bin/keyveil-gpg").into()),
            case["gitSigning"] == true
        );
        assert_eq!(
            state["gitSsh"]
                .as_array()
                .unwrap()
                .contains(&format!("{package}/bin/keyveil-ssh-keygen").into()),
            case["gitSigning"] == true
        );
        if case["pinentry"] == true {
            assert_eq!(state["pinentry"], format!("{package}/bin/keyveil-pinentry"));
        } else {
            assert!(!state["pinentry"].as_str().unwrap().contains("keyveil"));
        }
        assert_eq!(
            state["ssh"],
            if case["sshAskpass"] == true {
                format!("{package}/bin/keyveil-ssh-askpass")
            } else {
                "/existing/ssh-askpass".into()
            }
        );
        assert_eq!(
            state["require"],
            if case["sshAskpass"] == true {
                "prefer"
            } else {
                "force"
            }
        );
        assert_eq!(
            state["service"],
            format!("{package}/lib/systemd/user/keyveild.service")
        );
    }
}

#[test]
#[ignore = "evaluates agent services without activating them"]
fn desktop_agents_are_independently_opted_in() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new("nix").current_dir(repo).args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = options:
 let c = (project.inputs.home-manager.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
   home.username = "keyveil-eval";
   home.homeDirectory = "/tmp/keyveil-eval";
   home.stateVersion = "26.05";
   services.keyveil = { enable = true; } // options;
 } ]; }).config;
 in builtins.mapAttrs (_: v: { inherit (v.Service) ExecStart; inherit (v.Install) WantedBy; })
   (pkgs.lib.filterAttrs (n: _: pkgs.lib.hasPrefix "keyveil-" n) c.systemd.user.services);
in {
 default = evaluate {};
 disabled = evaluate { enable = false; polkitAgent = true; systemdPasswordAgent = true; };
 polkit = evaluate { polkitAgent = true; };
 systemd = evaluate { systemdPasswordAgent = true; };
 package = toString project.packages.${builtins.currentSystem}.default;
}
"#]).output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    for case in ["default", "disabled"] {
        assert_eq!(v[case], serde_json::json!({}));
    }
    for (kind, args) in [("polkit", ""), ("systemd", " --user")] {
        let name = format!("keyveil-{kind}-agent");
        let package = v["package"].as_str().unwrap();
        assert_eq!(
            v[kind],
            serde_json::json!({(name.clone()): {
                "ExecStart": [format!("{package}/bin/{name}{args}")],
                "WantedBy": ["graphical-session.target"]
            }})
        );
    }
}
