use std::process::Command;

#[test]
#[ignore = "builds two minimal HM generations, then activates only inside bubblewrap"]
fn agent_hooks_survive_reapplication_and_preserve_user_entries_on_removal() {
    use std::{fs, os::unix::fs::DirBuilderExt, path::Path};
    fn success(command: &mut Command) -> Vec<u8> {
        let out = command.output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
    }
    fn has_keyveil_hook(settings: &serde_json::Value) -> bool {
        settings["hooks"]["PreToolUse"]
            .as_array()
            .unwrap()
            .iter()
            .any(|group| {
                group["matcher"] == "Bash"
                    && group["hooks"].as_array().unwrap().iter().any(|hook| {
                        hook["type"] == "command"
                            && hook["command"]
                                .as_str()
                                .is_some_and(|command| command.ends_with(" pre-tool-use claude"))
                    })
            })
    }
    if std::env::current_exe().unwrap() == Path::new("/hm-test") {
        assert_eq!(
            fs::read_to_string("/etc/keyveil-hm-fixture").unwrap(),
            "isolated HM\n"
        );
        assert!(!Path::new("/nix/var/nix/daemon-socket/socket").exists());
        assert_eq!(
            fs::read_to_string("/proc/net/route")
                .unwrap()
                .lines()
                .count(),
            1
        );
        success(
            Command::new("nix-store")
                .arg("--load-db")
                .stdin(fs::File::open("/etc/metadata").unwrap()),
        );
        fs::create_dir_all("/home/fixture/.local/state/nix/profiles").unwrap();
        let generations = fs::read_to_string("/etc/generations").unwrap();
        let generations: Vec<_> = generations.lines().collect();
        assert_eq!(generations.len(), 2);
        for (index, generation) in [0, 0, 1].into_iter().map(|i| (i, generations[i])) {
            success(&mut Command::new(format!("{generation}/activate")));
            let settings: serde_json::Value =
                serde_json::from_slice(&fs::read("/home/fixture/.claude/settings.json").unwrap())
                    .unwrap();
            let hooks = settings["hooks"]["PreToolUse"].as_array().unwrap();
            assert!(hooks.contains(&serde_json::json!({"matcher":"Read","hooks":[]})));
            assert_eq!(hooks.len(), 2);
            assert_eq!(hooks.contains(&serde_json::json!({"matcher":"Write","hooks":[{"type":"command","command":"user-declared-hook"}]})), index == 1);
            assert_eq!(has_keyveil_hook(&settings), index == 0);
            for event in ["SessionStart", "PostModelSwitch", "SessionEnd"] {
                let groups = settings["hooks"][event].as_array().unwrap();
                assert_eq!(groups.len(), 2 - index);
                assert_eq!(groups[0]["hooks"][0]["command"], "user-command");
                if index == 0 {
                    assert!(
                        groups[1]["hooks"][0]["command"]
                            .as_str()
                            .unwrap()
                            .ends_with("/bin/keyveil claude-hook")
                    );
                }
            }
            let codex: serde_json::Value =
                serde_json::from_slice(&fs::read("/home/fixture/.codex/hooks.json").unwrap())
                    .unwrap();
            let groups = codex["hooks"]["PreToolUse"].as_array().unwrap();
            assert_eq!(groups.len(), 2 - index);
            assert_eq!(groups[0]["hooks"][0]["command"], "user-command");
            if index == 0 {
                assert_eq!(groups[1]["matcher"], "Bash");
                assert!(
                    groups[1]["hooks"][0]["command"]
                        .as_str()
                        .unwrap()
                        .ends_with("/bin/keyveil pre-tool-use codex")
                );
            }
            let plugins = Path::new("/home/fixture/.config/opencode/plugins");
            assert_eq!(
                fs::read_to_string(plugins.join("other.js")).unwrap(),
                "user"
            );
            for file in ["keyveil.js", "keyveil-pre-tool-use.js"] {
                assert_eq!(plugins.join(file).is_symlink(), index == 0);
            }
        }
        println!("\nKEYVEIL_HM_ACTIVATION_COMPLETE");
        return;
    }
    struct Stage(std::path::PathBuf);
    impl Drop for Stage {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    let stage_path = std::env::temp_dir().join(format!(
        "keyveil-hm-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::DirBuilder::new()
        .mode(0o700)
        .create(&stage_path)
        .unwrap();
    let stage = Stage(stage_path);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
  p = builtins.getFlake ("git+file://" + toString ./.);
  pkgs = p.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
  userHook = [ { hooks = [ { type = "command"; command = "user-command"; } ]; } ];
  make = enabled: (p.inputs.home-manager.lib.homeManagerConfiguration {
    inherit pkgs;
    modules = [ p.homeManagerModules.default {
      home.username = "fixture";
      home.homeDirectory = "/home/fixture";
      home.stateVersion = "26.05";
      services.keyveil = {
        enable = true;
        claudePreToolUse = enabled;
        claudeModelDisplay = enabled;
        codexPreToolUse = enabled;
        opencodeModelDisplay = enabled;
        opencodePreToolUse = enabled;
        package = pkgs.linkFarm "fixture" (map (name: {
          inherit name;
          path = pkgs.writeText "fixture-file" "[Unit]\nDescription=fixture only\n";
        }) [
          "lib/systemd/user/keyveild.service"
          "share/keyveil/integrations/opencode/keyveil.js"
          "share/keyveil/integrations/opencode/keyveil-pre-tool-use.js"
        ]);
      };
      xdg.configFile."opencode/plugins/other.js".text = "user";
      programs.codex = {
        enable = true;
        package = null;
        hooks.PreToolUse = userHook;
      };
      programs.claude-code = {
        enable = true;
        settings.hooks.SessionStart = userHook;
        settings.hooks.PostModelSwitch = userHook;
        settings.hooks.SessionEnd = userHook;
        package = null;
        settings.hooks.PreToolUse = [ { matcher = "Read"; hooks = []; } ]
          ++ pkgs.lib.optionals (!enabled) [ {
            matcher = "Write";
            hooks = [ { type = "command"; command = "user-declared-hook"; } ];
          } ];
      };
    } ];
  }).activationPackage;
in [ (make true) (make false) ]
"#;
    let built = success(Command::new("nix").current_dir(repo).args([
        "build",
        "--no-link",
        "--json",
        "--max-jobs",
        "1",
        "--cores",
        "1",
        "--impure",
        "--expr",
        expression,
    ]));
    let outputs: serde_json::Value = serde_json::from_slice(&built).unwrap();
    assert_eq!(outputs.as_array().unwrap().len(), 2);
    let mut generations = [String::new(), String::new()];
    for output in outputs.as_array().unwrap() {
        let path = output["outputs"]["out"].as_str().unwrap();
        let settings: serde_json::Value = serde_json::from_slice(
            &fs::read(Path::new(path).join("home-files/.claude/settings.json")).unwrap(),
        )
        .unwrap();
        let index = usize::from(!has_keyveil_hook(&settings));
        assert!(generations[index].is_empty(), "duplicate generation state");
        generations[index] = path.into();
    }
    assert!(generations.iter().all(|g| !g.is_empty()));
    fs::write(stage.0.join("generations"), generations.join("\n")).unwrap();
    let nix = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|p| p.join("nix-store"))
        .find(|p| p.is_file())
        .unwrap();
    let nix_root = fs::canonicalize(nix)
        .unwrap()
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned();
    let nix_bin = nix_root.join("bin");
    let store = nix_bin.join("nix-store");
    let closure = String::from_utf8(success(
        Command::new(&store)
            .arg("-qR")
            .arg(&nix_root)
            .args(&generations),
    ))
    .unwrap();
    let metadata = success(Command::new(&store).arg("--dump-db").args(closure.lines()));
    fs::write(stage.0.join("metadata"), metadata).unwrap();
    let status = fs::read_to_string("/proc/self/status").unwrap();
    let id = |kind: &str| {
        status
            .lines()
            .find(|s| s.starts_with(kind))
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap()
    };
    assert_ne!(id("Uid:"), "0", "run the fixture as an unprivileged user");
    fs::write(
        stage.0.join("passwd"),
        format!(
            "fixture:x:{}:{}::/home/fixture:/bin/sh\n",
            id("Uid:"),
            id("Gid:")
        ),
    )
    .unwrap();
    fs::write(
        stage.0.join("group"),
        format!("fixture:x:{}:\n", id("Gid:")),
    )
    .unwrap();
    fs::write(
        stage.0.join("nsswitch.conf"),
        "passwd: files\ngroup: files\n",
    )
    .unwrap();
    fs::write(stage.0.join("keyveil-hm-fixture"), "isolated HM\n").unwrap();
    let bwrap = std::env::var_os("KEYVEIL_TEST_BWRAP").unwrap_or_else(|| "bwrap".into());
    let mut isolated = Command::new(bwrap);
    isolated.args([
        "--unshare-all",
        "--die-with-parent",
        "--clearenv",
        "--tmpfs",
        "/nix/store",
    ]);
    for path in closure.lines() {
        isolated.args(["--ro-bind", path, path]);
    }
    isolated
        .arg("--ro-bind")
        .arg(std::env::current_exe().unwrap())
        .arg("/hm-test")
        .arg("--ro-bind")
        .arg(&stage.0)
        .arg("/etc")
        .args([
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--dir",
            "/home/fixture",
            "--dir",
            "/nix/var/nix",
            "--setenv",
            "HOME",
            "/home/fixture",
            "--setenv",
            "USER",
            "fixture",
            "--setenv",
            "PATH",
        ])
        .arg(nix_bin)
        .args([
            "--setenv",
            "NIX_REMOTE",
            "local",
            "--setenv",
            "NIX_CONFIG",
            "substituters =\nbuild-users-group =\n",
            "--chdir",
            "/tmp",
            "--",
            "/hm-test",
            "--exact",
            "agent_hooks_survive_reapplication_and_preserve_user_entries_on_removal",
            "--ignored",
            "--nocapture",
        ]);
    let output = String::from_utf8(success(&mut isolated)).unwrap();
    assert!(
        output
            .lines()
            .any(|line| line == "KEYVEIL_HM_ACTIVATION_COMPLETE")
    );
    assert!(output.contains("test result: ok. 1 passed;"));
}

#[test]
#[ignore = "evaluates plugin settings without activating them"]
fn bundled_plugins_use_settings_and_keep_ssh_add() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix").current_dir(repo).args(["eval","--offline","--json","--impure","--expr",r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = enable: generic: let c = (project.inputs.home-manager.lib.homeManagerConfiguration {
  inherit pkgs;
  modules = [ project.homeManagerModules.default {
    home.username = "keyveil-eval";
    home.homeDirectory = "/tmp/keyveil-eval";
    home.stateVersion = "26.05";
    targets.genericLinux.enable = generic;
    services.keyveil = {
      enable = true;
      sshAskpass = true;
      settings.plugins = {
        ssh = { inherit enable; };
        age.enable = true;
        pkcs11.enable = true;
        nh.enable = !generic;
      };
    };
  } ];
 }).config;
 in {
   alias = c.home.shellAliases.ssh or null;
   add = c.home.shellAliases.ssh-add;
   paths = c.home.sessionPath;
   activation = c.home.activation.keyveilPlugins.data;
   package = toString c.services.keyveil.package;
   separate = builtins.any (p: pkgs.lib.hasPrefix "keyveil-plugin-" (p.pname or "")) c.home.packages;
 };
in [ (evaluate true true) (evaluate true false) (evaluate false false) ]
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let cases: Vec<serde_json::Value> = serde_json::from_slice(&output.stdout).unwrap();
    for (index, c) in cases.iter().enumerate() {
        assert_eq!(c["alias"].is_null(), index < 2);
        assert_eq!(c["separate"], false);
        let pkg = c["package"].as_str().unwrap();
        assert_eq!(c["add"], format!("{pkg}/bin/keyveil-ssh-add"));
        assert!(
            c["activation"]
                .as_str()
                .unwrap()
                .contains(&format!("{pkg}/bin/keyveil plugins apply"))
        );
        assert!(
            c["paths"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str().unwrap().ends_with("/keyveil/current/bin"))
        );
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
  services.keyveil = { inherit enable installSkill; gitSigning.openpgp = true; pinentry = true; sshAskpass = true; };
 } ]; }).config;
 in {
 packagePresent = builtins.elem keyveil c.home.packages;
 git = if c.programs.git.enable then (pkgs.lib.last c.programs.git.includes).contents.gpg.openpgp.program else null;
 pinentry = if c.programs.gpg.enable && c.services.gpg-agent.enable then
   pkgs.lib.getExe' c.services.gpg-agent.pinentry.package c.services.gpg-agent.pinentry.program else null;
 askpass = c.home.sessionVariables.SSH_ASKPASS or null;
 ssh = c.home.shellAliases.ssh or null;
 add = c.home.shellAliases.ssh-add or null;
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
        for key in ["git", "pinentry", "askpass", "ssh", "add"] {
            assert!(disabled[key].is_null());
        }
        assert!(disabled["service"].is_null() && disabled["skill"].is_null());
        assert!(disabled["wants"].is_null());
    }
    for name in ["enabled", "withSkill"] {
        let case = &result[name];
        assert_eq!(case["packagePresent"], true);
        assert_eq!(case["git"], format!("{package}/bin/keyveil-gpg"));
        assert!(case["pinentry"].is_null());
        assert!(case["askpass"].is_null());
        assert_eq!(case["ssh"], format!("{package}/bin/keyveil-ssh"));
        assert_eq!(case["add"], format!("{package}/bin/keyveil-ssh-add"));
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
  transport = builtins.any (i: (i.contents.url."keyveil::https://".insteadOf or null) == "https://") c.programs.git.includes;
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
 enabledPreserved = evaluate true true false true;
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
        let git = case["enable"] == true && case["git"] == true;
        assert_eq!(case["result"]["gitEnabled"], git);
        assert_eq!(case["result"]["transport"], git);
        assert!(case["result"]["git"].is_null());
        if case["enable"] == true && case["sudo"] == true {
            assert_eq!(
                case["result"]["sudo"],
                format!("{package}/bin/keyveil-sudo-askpass")
            );
        } else {
            assert!(case["result"]["sudo"].is_null());
        }
        assert!(case["result"]["ssh"].is_null());
        for key in ["gpgEnabled", "agentEnabled"] {
            assert_eq!(case["result"][key], false, "{case}");
        }
        assert_eq!(case["result"]["assertionsPassed"], true);
    }
    for name in ["preserved", "enabledPreserved", "disabledPreserved"] {
        assert_eq!(result[name]["git"], "/existing/git-askpass");
        assert_eq!(result[name]["sudo"], "/existing/sudo-askpass");
    }
}

#[test]
#[ignore = "runs Home Manager shell initialization without activating it or invoking sudo"]
fn sudo_alias_only_applies_to_local_interactive_wayland_shells() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
  project = builtins.getFlake ("git+file://" + toString ./.);
  pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
  helper = executable: pkgs.writeTextFile {
    name = "keyveil-test-askpass";
    destination = "/bin/keyveil-sudo-askpass";
    inherit executable;
    text = "";
  };
  evaluate = settings: (project.inputs.home-manager.lib.homeManagerConfiguration {
    inherit pkgs;
    modules = [ project.homeManagerModules.default {
      home.username = "fixture";
      home.homeDirectory = "/home/fixture";
      home.stateVersion = "26.05";
      programs.bash = { enable = true; enableCompletion = false; };
      programs.zsh = { enable = true; enableCompletion = false; };
      programs.fish.enable = true;
      services.keyveil = { enable = true; sudoAskpass = true; package = helper true; } // settings;
    } ];
  }).config;
  init = c: {
    bash = c.programs.bash.initExtra;
    zsh = c.programs.zsh.initContent;
    fish = c.programs.fish.interactiveShellInit;
  };
  enabled = evaluate { sudoAlias = true; };
  nonExecutable = evaluate { sudoAlias = true; package = helper false; };
in pkgs.writeText "keyveil-shell-init.json" (builtins.toJSON {
  shells = {
    bash = "${pkgs.bashInteractive}/bin/bash";
    zsh = "${pkgs.zsh}/bin/zsh";
    fish = "${pkgs.fish}/bin/fish";
  };
  askpass = enabled.home.sessionVariables.SUDO_ASKPASS;
  invalidAskpass = nonExecutable.home.sessionVariables.SUDO_ASKPASS;
  nonExecutable = init nonExecutable;
  enabled = init enabled;
  default = init (evaluate {});
  disabled = init (evaluate { enable = false; sudoAlias = true; });
  withoutAskpass = init (evaluate { sudoAskpass = false; sudoAlias = true; });
})
"#;
    let output = Command::new("nix")
        .current_dir(repo)
        .args([
            "build",
            "--impure",
            "--no-link",
            "--print-out-paths",
            "--expr",
            expression,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let path = std::str::from_utf8(&output.stdout).unwrap().trim();
    let config: serde_json::Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    for (name, shell) in config["shells"].as_object().unwrap() {
        let askpass = config["askpass"].as_str().unwrap();
        let run = |mode: &str, interactive: bool, overrides: &[(&str, &str)], before: &str| {
            let mut command = Command::new(shell.as_str().unwrap());
            command
                .env_clear()
                .env("HOME", "/dev/null")
                .env("WAYLAND_DISPLAY", "wayland-1")
                .env("SUDO_ASKPASS", askpass)
                .envs(overrides.iter().copied());
            match name.as_str() {
                "bash" => command.args(["--noprofile", "--norc"]),
                "zsh" => command.arg("-f"),
                "fish" => command.arg("--no-config"),
                _ => unreachable!(),
            };
            let init = config[mode][name].as_str().unwrap();
            let result = command
                .arg(if interactive { "-ic" } else { "-c" })
                .arg(format!("{before}\n{init}\nalias"))
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{name}: {}",
                String::from_utf8_lossy(&result.stderr)
            );
            String::from_utf8(result.stdout).unwrap()
        };
        let local = run("enabled", true, &[], "");
        assert!(local.contains("sudo -A"), "{name}: {local}");
        for mode in ["default", "disabled", "withoutAskpass"] {
            assert!(
                !run(mode, true, &[], "").contains("sudo -A"),
                "{name} {mode}"
            );
        }
        assert!(
            !run("enabled", false, &[], "").contains("sudo -A"),
            "{name}"
        );
        let invalid = config["invalidAskpass"].as_str().unwrap();
        assert!(
            !run("nonExecutable", true, &[("SUDO_ASKPASS", invalid)], "").contains("sudo -A"),
            "{name}"
        );
        let (alias, function) = if name == "fish" {
            ("alias sudo 'user-sudo'", "function sudo; end")
        } else {
            ("alias sudo='user-sudo'", "sudo() { :; }")
        };
        assert!(
            run("enabled", true, &[], alias).contains("user-sudo"),
            "{name}"
        );
        assert!(
            !run("enabled", true, &[], function).contains("sudo -A"),
            "{name}"
        );
        for (var, value) in [
            ("WAYLAND_DISPLAY", ""),
            ("SSH_CONNECTION", "remote"),
            ("SSH_CLIENT", "remote"),
            ("SSH_TTY", "/dev/pts/1"),
            ("SUDO_ASKPASS", ""),
            ("SUDO_ASKPASS", "/bin/sh"),
        ] {
            assert!(
                !run("enabled", true, &[(var, value)], "").contains("sudo -A"),
                "{name} {var}"
            );
        }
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
  services.keyveil = {
    enable = true;
    inherit pinentry sshAskpass;
    gitSigning = { openpgp = gitSigning; ssh = gitSigning; };
  };
  programs.git.enable = true;
  programs.git.settings.gpg.program = "/existing/gpg";
  programs.git.settings.gpg.format = "ssh";
  services.gpg-agent = {
   enable = true;
   pinentry.package = pkgs.pinentry-qt;
  };
  home.sessionVariables = {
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
  alias = c.home.shellAliases.ssh or null;
  add = c.home.shellAliases.ssh-add or null;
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
        assert!(state["pinentry"].as_str().unwrap().contains("pinentry-qt"));
        assert_eq!(state["ssh"], "/existing/ssh-askpass");
        assert_eq!(state["require"], "force");
        if case["sshAskpass"] == true {
            assert_eq!(state["alias"], format!("{package}/bin/keyveil-ssh"));
            assert_eq!(state["add"], format!("{package}/bin/keyveil-ssh-add"));
        } else {
            assert!(state["alias"].is_null() && state["add"].is_null());
        }
        assert_eq!(
            state["service"],
            format!("{package}/lib/systemd/user/keyveild.service")
        );
    }
}

#[test]
#[ignore = "reads generated Home Manager Git configurations without activating them"]
fn git_signing_only_overrides_the_selected_programs() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let expression = r#"
let
  project = builtins.getFlake ("git+file://" + toString ./.);
  pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
  package = pkgs.emptyDirectory;
  evaluate = openpgp: ssh: let
    c = (project.inputs.home-manager.lib.homeManagerConfiguration {
      inherit pkgs;
      modules = [ project.homeManagerModules.default {
        home = { username = "fixture"; homeDirectory = "/home/fixture"; stateVersion = "26.05"; };
        services.keyveil = { enable = true; inherit package; gitSigning = { inherit openpgp ssh; }; };
        programs.git.enable = true;
        programs.git.settings = {
          gpg.openpgp.program = "/existing/gpg";
          gpg.ssh.program = "/existing/ssh-keygen";
          gpg.format = "ssh";
          user.signingKey = "fixture-key";
          commit.gpgSign = true;
          tag.gpgSign = false;
        };
      } ];
    }).config;
    file = c.xdg.configFile."git/config".source;
  in {
    inherit openpgp ssh;
    gpg = c.programs.gpg.enable;
    config = builtins.seq (builtins.readFile file) (toString file);
  };
in {
  package = toString package;
  cases = [ (evaluate false false) (evaluate true false) (evaluate false true) (evaluate true true) ];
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
    let package = result["package"].as_str().unwrap();
    for case in result["cases"].as_array().unwrap() {
        let get = |key: &str| {
            let output = Command::new("git")
                .args([
                    "config",
                    "--includes",
                    "--file",
                    case["config"].as_str().unwrap(),
                    "--get",
                    key,
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{key}: {}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap().trim().to_owned()
        };
        assert_eq!(case["gpg"], case["openpgp"]);
        for (kind, program) in [("openpgp", "gpg"), ("ssh", "ssh-keygen")] {
            let expected = if case[kind] == true {
                format!("{package}/bin/keyveil-{program}")
            } else {
                format!("/existing/{program}")
            };
            assert_eq!(get(&format!("gpg.{kind}.program")), expected);
        }
        assert_eq!(get("gpg.format"), "ssh");
        assert_eq!(get("user.signingKey"), "fixture-key");
        assert_eq!(get("commit.gpgSign"), "true");
        assert_eq!(get("tag.gpgSign"), "false");
    }
}

fn verify_agent_order(agents: &serde_json::Value, systemd: &str) {
    use std::{fs, os::unix::fs::symlink};

    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let wants = root.join("graphical-session.target.wants");
    fs::create_dir(&wants).unwrap();
    // Without the bus socket systemd drops the Type=dbus keyring job.
    fs::write(root.join("dbus.socket"), "[Socket]\nListenStream=%t/bus\n").unwrap();
    fs::write(root.join("dbus.service"), "[Service]\nExecStart=true\n").unwrap();
    let install = |name: &str, unit: &str| {
        let file = format!("{name}.service");
        fs::write(root.join(&file), unit).unwrap();
        symlink(root.join(&file), wants.join(file)).unwrap();
    };
    install(
        "keyveild",
        include_str!("../../../systemd/keyveild.service"),
    );
    for (name, unit) in agents.as_object().unwrap() {
        install(name, unit.as_str().unwrap());
    }
    let output = Command::new(format!("{systemd}/bin/systemd-analyze"))
        .env(
            "SYSTEMD_UNIT_PATH",
            format!("{}:{systemd}/example/systemd/user", root.display()),
        )
        .env("XDG_RUNTIME_DIR", root)
        .env("LC_ALL", "C")
        .args([
            "--user",
            "--man=no",
            "--generators=no",
            "verify",
            "graphical-session.target",
        ])
        .output()
        .unwrap();
    // A cycle can be broken by deleting an agent job with a successful exit status.
    assert!(
        output.status.success()
            && !String::from_utf8_lossy(&output.stderr).contains("ordering cycle"),
        "{output:?}"
    );
}

#[test]
#[ignore = "generates and verifies Home Manager agent units without activating them"]
fn desktop_agents_are_independently_opted_in() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new("nix").current_dir(repo).args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 package = pkgs.emptyDirectory;
 evaluate = options:
 let c = (project.inputs.home-manager.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
   home.username = "keyveil-eval";
   home.homeDirectory = "/tmp/keyveil-eval";
   home.stateVersion = "26.05";
   services.keyveil = { enable = true; inherit package; } // options;
 } ]; }).config;
 in builtins.mapAttrs (name: _: let
   unit = c.xdg.configFile."systemd/user/${name}.service".source;
   link = c.xdg.configFile."systemd/user/graphical-session.target.wants/${name}.service".source;
 in assert unit == link; builtins.readFile unit)
   (pkgs.lib.filterAttrs (n: _: pkgs.lib.hasPrefix "keyveil-" n) c.systemd.user.services);
 all = { polkitAgent = true; gnomeKeyring = true; systemdPasswordAgentSystemWide = true; };
in {
 default = evaluate {};
 disabled = evaluate (all // { enable = false; });
 polkit = evaluate { polkitAgent = true; };
 keyring = evaluate { gnomeKeyring = true; };
 systemd = evaluate { systemdPasswordAgentSystemWide = true; };
 together = evaluate all;
 package = toString package;
 systemdPackage = toString pkgs.systemd;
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
    assert_eq!(v["together"].as_object().unwrap().len(), 3);
    for scenario in ["polkit", "keyring", "systemd", "together"] {
        verify_agent_order(&v[scenario], v["systemdPackage"].as_str().unwrap());
    }
    for (kind, name, args) in [
        ("polkit", "keyveil-polkit-agent", ""),
        ("keyring", "keyveil-keyring", ""),
        ("systemd", "keyveil-systemd-agent-system", " --system"),
    ] {
        let package = v["package"].as_str().unwrap();
        let executable = name.trim_end_matches("-system");
        assert_eq!(v[kind].as_object().unwrap().len(), 1);
        assert_eq!(v[kind][name], v["together"][name]);
        let unit = v[kind][name].as_str().unwrap();
        for directive in [
            "After=graphical-session.target",
            "After=keyveild.service",
            "Requires=keyveild.service",
            "PartOf=graphical-session.target",
            "WantedBy=graphical-session.target",
            &format!("ExecStart={package}/bin/{executable}{args}"),
        ] {
            assert!(
                unit.lines().any(|line| line == directive),
                "{name}: {directive}"
            );
        }
    }
    let removed = Command::new("nix")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args([
            "eval",
            "--json",
            "--impure",
            "--expr",
            r#"
let
  project = builtins.getFlake ("git+file://" + toString ./.);
  pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
  c = (project.inputs.home-manager.lib.homeManagerConfiguration {
    inherit pkgs;
    modules = [ project.homeManagerModules.default {
      home.username = "keyveil-eval";
      home.homeDirectory = "/tmp/keyveil-eval";
      home.stateVersion = "26.05";
      services.keyveil = { enable = true; systemdPasswordAgent = true; };
    } ];
  }).config;
in c.home.activationPackage.drvPath
"#,
        ])
        .output()
        .unwrap();
    assert!(!removed.status.success());
    let explanation = String::from_utf8_lossy(&removed.stderr);
    assert!(explanation.contains("services.keyveil.systemdPasswordAgent"));
    assert!(explanation.contains("requests cannot authenticate their issuer"));
}

#[test]
#[ignore = "evaluates Claude Code hook composition without activation"]
fn claude_pre_tool_use_is_opt_in_and_composes_with_existing_hooks() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let result = Command::new("nix")
        .current_dir(repo)
        .args([
            "eval",
            "--json",
            "--impure",
            "--expr",
            r#"
let
  project = builtins.getFlake ("git+file://" + toString ./.);
  pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
  hooks = enabled: let c = (project.inputs.home-manager.lib.homeManagerConfiguration {
    inherit pkgs;
    modules = [ project.homeManagerModules.default {
      home.username = "test";
      home.homeDirectory = "/tmp/test";
      home.stateVersion = "26.05";
      services.keyveil.enable = true;
      services.keyveil.claudePreToolUse = enabled;
      programs.claude-code.enable = true;
      programs.claude-code.package = null;
      programs.claude-code.mutableSettings = false;
      programs.claude-code.settings.hooks.PreToolUse = [ { matcher = "Read"; hooks = []; } ];
    } ];
  }).config;
  in assert builtins.hasAttr "${c.programs.claude-code.configDir}/settings.json" c.home.file;
     c.programs.claude-code.settings.hooks.PreToolUse;
in [ (hooks false) (hooks true) ]
"#,
        ])
        .output()
        .unwrap();
    assert!(result.status.success());
    let hooks: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(hooks[0].as_array().unwrap().len(), 1);
    assert_eq!(hooks[1].as_array().unwrap().len(), 2);
    assert!(hooks[1].as_array().unwrap().contains(&hooks[0][0]));
}

#[test]
#[ignore = "evaluates Claude hook safety assertions without activation"]
fn claude_pre_tool_use_rejects_disabled_hooks_and_mutable_settings() {
    let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let output = Command::new("nix")
        .current_dir(repo)
        .args([
            "eval",
            "--json",
            "--impure",
            "--expr",
            r#"
let
  project = builtins.getFlake ("git+file://" + toString ./.);
  pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
  hm = project.inputs.home-manager;
  lib = import (hm + "/modules/lib/stdlib-extended.nix") pkgs.lib;
  baseModules = import (hm + "/modules/modules.nix") { inherit pkgs lib; };
  evaluate = options: let
    modules = [ project.homeManagerModules.default {
      home.username = "test";
      home.homeDirectory = "/tmp/test";
      home.stateVersion = "26.05";
      services.keyveil.enable = true;
      services.keyveil.claudePreToolUse = true;
      programs.claude-code = { enable = true; package = null; } // options;
    } ];
    checked = (hm.lib.homeManagerConfiguration { inherit pkgs modules; }).config;
    # Inspect the same HM modules before its wrapper throws on failed assertions.
    raw = (lib.evalModules {
      modules = modules ++ baseModules;
      class = "homeManager";
      specialArgs.modulesPath = toString (hm + "/modules");
    }).config;
  in {
    rejected = !(builtins.tryEval (builtins.deepSeq checked.assertions true)).success;
    failures = map (a: a.message) (builtins.filter (a: !a.assertion) raw.assertions);
  };
in {
  valid = evaluate {};
  disabled = evaluate { enable = false; };
  mutable = evaluate { mutableSettings = true; };
  hooksDisabled = evaluate { settings.disableAllHooks = true; };
}
"#,
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        v,
        serde_json::json!({
            "valid": {"rejected":false,"failures":[]},
            "disabled": {"rejected":true,"failures":["services.keyveil.claudePreToolUse requires programs.claude-code.enable."]},
            "mutable": {"rejected":true,"failures":["services.keyveil.claudePreToolUse requires immutable Claude Code settings so disabling it removes the hook."]},
            "hooksDisabled": {"rejected":true,"failures":["services.keyveil.claudePreToolUse requires Claude Code hooks to remain enabled."]}
        })
    );
}

#[test]
#[ignore = "evaluates independent Home Manager integrations"]
fn agent_hooks_are_independent_and_leave_codex_settings_alone() {
    let result = Command::new("nix")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(["eval", "--json", "--impure", "--expr", r#"
let
  p = builtins.getFlake ("git+file://" + toString ./.);
  pkgs = p.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
  evaluate = options: let
    c = (p.inputs.home-manager.lib.homeManagerConfiguration {
      inherit pkgs;
      modules = [ p.homeManagerModules.default {
        home.username = "test";
        home.homeDirectory = "/tmp/test";
        home.stateVersion = "26.05";
        services.keyveil = { enable = true; } // options;
        programs.claude-code = { enable = true; package = null; };
        programs.codex = { enable = true; package = null; };
      } ];
    }).config;
  in {
    claude = builtins.attrNames (c.programs.claude-code.settings.hooks or {});
    codex = builtins.attrNames c.programs.codex.hooks;
    settings = c.programs.codex.settings;
    plugins = builtins.filter (pkgs.lib.hasPrefix "opencode/plugins/") (builtins.attrNames c.xdg.configFile);
  };
in [
  (evaluate {})
  (evaluate { claudeModelDisplay = true; opencodeModelDisplay = true; })
  (evaluate { claudePreToolUse = true; opencodePreToolUse = true; })
  (evaluate { codexPreToolUse = true; })
]
"#])
        .output().unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let cases: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
    let settings = &cases[0]["settings"];
    assert_eq!(
        cases,
        serde_json::json!([
            {"claude":[], "codex":[], "settings":settings, "plugins":[]},
            {"claude":["PostModelSwitch","SessionEnd","SessionStart"], "codex":[], "settings":settings, "plugins":["opencode/plugins/keyveil.js"]},
            {"claude":["PreToolUse"], "codex":[], "settings":settings, "plugins":["opencode/plugins/keyveil-pre-tool-use.js"]},
            {"claude":[], "codex":["PreToolUse"], "settings":settings, "plugins":[]}
        ])
    );
}
