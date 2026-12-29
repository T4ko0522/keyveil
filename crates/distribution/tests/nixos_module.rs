use std::process::{Command, Output};

fn evaluate(expression: &str) -> Output {
    Command::new("nix")
        .current_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
        .args(["eval", "--json", "--impure", "--expr", expression])
        .output()
        .unwrap()
}

fn assert_configuration(expression: &str) {
    let output = evaluate(expression);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    for (name, value) in result.as_object().unwrap() {
        assert_eq!(value, true, "{name}");
    }
}

#[test]
#[ignore = "evaluates an incomplete display configuration without activating it"]
fn missing_user_compositor_explains_which_option_to_set_when_forcing_the_broker() {
    let output = evaluate(
        r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 system = project.inputs.nixpkgs.lib.nixosSystem {
  system = builtins.currentSystem;
  modules = [ project.nixosModules.default {
    system.stateVersion = "26.05";
    users.users.fixture = { isNormalUser = true; uid = 1100; };
    services.keyveil = {
      enable = true;
      sudoBroker = { enable = true; user = "fixture"; };
    };
  } ];
 };
in system.config.systemd.services."keyveil-sudo@".serviceConfig.ExecStart
"#,
    );
    assert!(!output.status.success());
    let message = String::from_utf8_lossy(&output.stderr);
    assert!(
        message.contains("services.keyveil.userCompositor"),
        "{message}"
    );
}

#[test]
#[ignore = "evaluates a NixOS Sway module with different launcher options"]
fn sway_uses_the_nixos_default_launcher_without_requiring_its_wrapper_options() {
    assert_configuration(
        r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 evaluate = { withApply ? true, withXwayland ? true, userCompositor ? null }:
 project.inputs.nixpkgs.lib.nixosSystem {
  system = builtins.currentSystem;
  modules = [ project.nixosModules.default ({ lib, pkgs, ... }: {
   disabledModules = [ "programs/wayland/sway.nix" ];
   options.programs.sway = {
    enable = lib.mkEnableOption "Sway";
    package = lib.mkPackageOption pkgs "sway" {} // lib.optionalAttrs withApply {
     apply = package: package.override {
      isNixOS = true;
      enableXWayland = false;
      extraOptions = [ "--verbose" ];
     };
    };
   } // lib.optionalAttrs withXwayland { xwayland.enable = lib.mkEnableOption "XWayland"; };
   config = {
    system.stateVersion = "26.05";
    programs.sway.enable = true;
    users.users.fixture = { isNormalUser = true; uid = 1100; };
    services.keyveil = {
     enable = true;
     inherit userCompositor;
     sudoBroker = { enable = true; user = "fixture"; };
    };
   };
  }) ];
 };
 system = evaluate {};
 cfg = system.config;
 deployment = config: builtins.fromJSON (builtins.unsafeDiscardStringContext config.environment.etc."keyveil/compositor.json".text);
 profile = deployment cfg;
 inherit (profile) executable;
 requiresExplicit = args: builtins.any
   (check: !check.assertion && system.pkgs.lib.hasInfix "services.keyveil.userCompositor" check.message)
   (evaluate args).config.assertions;
 explicit = evaluate { withApply = false; userCompositor = { inherit executable; placement = "session"; }; };
in {
 pinned = builtins.elem (builtins.dirOf (builtins.dirOf executable)) cfg.programs.sway.package.paths
   && system.pkgs.lib.hasSuffix "/bin/sway" executable;
 session = profile.placement == "session";
 noApply = requiresExplicit { withApply = false; };
 noXwaylandOption = requiresExplicit { withXwayland = false; };
 explicitWins = deployment explicit.config == profile;
}
"#,
    );
}

#[test]
#[ignore = "evaluates the protected user-compositor services without activating them"]
fn user_compositor_connectors_are_private_to_their_respective_brokers() {
    assert_configuration(
        r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 display = { user = "fixture"; };
 evaluate = { niri ? false, package ? pkgs.niri, sway ? {}, labwc ? false, target ? display,
              credentials ? target, userCompositor ? null }: (project.inputs.nixpkgs.lib.nixosSystem {
  system = builtins.currentSystem;
  modules = [ project.nixosModules.default {
   system.stateVersion = "26.05";
   programs.niri = { enable = niri; inherit package; };
   programs.sway = sway;
   programs.labwc.enable = labwc;
   users.users.fixture = { isNormalUser = true; uid = 1100; };
   services.keyveil = {
    enable = true;
    sudoBroker = target // {enable = true;};
    credentialBroker = credentials // {
      sudo.enable = true;
      openpgp.enable = true;
      ssh.enable = true;
      git = { enable = true; repositories = [ "https://example.org/repo" ]; };
    };
   } // pkgs.lib.optionalAttrs (userCompositor != null) { inherit userCompositor; };
  } ];
 }).config;
 stock = evaluate { niri = true; };
 cfg = evaluate { niri = true; package = pkgs.niri.overrideAttrs { pname = "custom-niri"; }; };
 sway = evaluate { sway.enable = true; };
 customLauncher = evaluate { sway = { enable = true; package = pkgs.sway.overrideAttrs {
   postBuild = "echo custom";
 }; }; };
 pureWayland = evaluate { sway = { enable = true; xwayland.enable = false; extraOptions = [ "--verbose" ]; }; };
 systemTarget = display // { compositorUnit = "example.service"; waylandSocket = "/run/display"; };
 profile = { executable = "${pkgs.labwc}/bin/labwc"; placement = "session"; };
 explicit = evaluate { userCompositor = profile; niri = true; sway.enable = true; };
 literal = evaluate { userCompositor = profile // {
   executable = /. + (builtins.unsafeDiscardStringContext profile.executable);
 }; };
 otherDesktop = evaluate { labwc = true; userCompositor = profile; };
 invalidProfile = userCompositor: !(builtins.tryEval
   (builtins.deepSeq (evaluate { inherit userCompositor; }).services.keyveil.userCompositor true)).success;
 # Preserve the executable's store dependency in the installed file.
 # Only the test's JSON decoder requires a context-free string.
 profileText = config: config.environment.etc."keyveil/compositor.json".text;
 deployment = config: builtins.fromJSON (builtins.unsafeDiscardStringContext (profileText config));
 compositor = config: (deployment config).executable;
 private = role: let
    name = "keyveil-${role}";
    endpoint = "${name}-display";
    socket = cfg.systemd.sockets.${endpoint};
    connector = cfg.systemd.services."${endpoint}@".serviceConfig;
    broker = cfg.systemd.services."${name}@".serviceConfig;
 in socket.listenStreams == ["/run/${endpoint}.sock"]
    && socket.socketConfig.SocketUser == name
    && socket.socketConfig.SocketMode == "0600"
    && socket.socketConfig.Accept
    && connector.User == "fixture" && !(builtins.hasAttr endpoint cfg.users.users)
    && connector.NoNewPrivileges && connector.CapabilityBoundingSet == ""
    && connector.AmbientCapabilities == ""
    && connector.StandardInput == "socket" && connector.RuntimeMaxSec == 3
    && builtins.all (p: builtins.elem p connector.InaccessiblePaths) [ "-/home" "-/root" ]
    && pkgs.lib.hasSuffix "/bin/keyveil-display-connect 1100" connector.ExecStart
    && broker.CapabilityBoundingSet == ""
    && pkgs.lib.hasSuffix "1100 user/user-manager /run/${endpoint}.sock" broker.ExecStart;
 rejected = config: builtins.any
   (check: !check.assertion && pkgs.lib.hasPrefix "Keyveil display" check.message)
   config.assertions;
in {
 noController = !(cfg.systemd.services ? keyveil-display-controller)
   && !(cfg.users.groups ? keyveil-display-clients)
   && builtins.all (p: !(pkgs.lib.hasInfix "org.keyveil.Display1" (toString p))) cfg.services.dbus.packages;
 roles = builtins.all private [ "sudo" "sudo-input" "gpg" "git" "ssh" ];
 storePolicy = builtins.all (system:
   builtins.hasContext (profileText system)
   && (deployment system).trust == { read-only-under = builtins.storeDir; }) [cfg sway explicit];
 diagnostic = (deployment cfg).placement == "user-manager";
 pinned = compositor cfg == "${cfg.programs.niri.package}/bin/niri"
   && cfg.programs.niri.package != pkgs.niri;
 packageUpdate = compositor stock == "${pkgs.niri}/bin/niri"
   && compositor stock != compositor cfg;
 swayProfile = !(rejected sway)
   && builtins.elem (builtins.dirOf (builtins.dirOf (compositor sway))) sway.programs.sway.package.paths
   && compositor sway == "${pkgs.sway-unwrapped.overrideAttrs { isNixOS = true; }}/bin/sway"
   && (deployment sway).placement == "session"
   && pkgs.lib.hasSuffix "1100 user/session /run/keyveil-sudo-display.sock" sway.systemd.services."keyveil-sudo@".serviceConfig.ExecStart;
 configuredSway = !(rejected pureWayland) && compositor pureWayland != compositor sway
   && builtins.elem (builtins.dirOf (builtins.dirOf (compositor pureWayland))) pureWayland.programs.sway.package.paths;
 noCompositor = rejected (evaluate {});
 ambiguous = rejected (evaluate { niri = true; sway.enable = true; });
 noSwayPackage = rejected (evaluate { sway = { enable = true; package = null; }; });
 customSway = rejected (evaluate { sway = { enable = true; package = pkgs.sway.override {
   sway-unwrapped = pkgs.sway-unwrapped.overrideAttrs { pname = "different-sway"; };
 }; }; });
 customWrapper = customLauncher.programs.sway.package.paths == sway.programs.sway.package.paths
   && rejected customLauncher;
 otherDesktopProfile = !(rejected otherDesktop)
   && compositor otherDesktop == "${otherDesktop.programs.labwc.package}/bin/labwc"
   && (deployment otherDesktop).placement == "session"
   && pkgs.lib.hasSuffix "1100 user/session /run/keyveil-sudo-display.sock" otherDesktop.systemd.services."keyveil-sudo@".serviceConfig.ExecStart;
 explicitProfile = !(rejected explicit) && compositor explicit == profile.executable
   && (deployment explicit).placement == profile.placement
   && pkgs.lib.hasSuffix "1100 user/session /run/keyveil-ssh-display.sock" explicit.systemd.services."keyveil-ssh@".serviceConfig.ExecStart;
 literalPath = compositor literal == profile.executable;
 nonStoreExecutable = invalidProfile (profile // { executable = "/run/user/1100/desktop"; });
 invalidPlacement = invalidProfile (profile // { placement = "other"; });
 missingPlacement = invalidProfile { inherit (profile) executable; };
 missingSocket = rejected (evaluate { niri = true; target = display // { compositorUnit = "example.service"; }; });
 missingUnit = rejected (evaluate { niri = true; target = display // { waylandSocket = "/run/user/1100/wayland-1"; }; });
 systemMode = let system = evaluate { target = systemTarget; }; in
   !(rejected system) && !(system.systemd.services ? keyveil-display-controller)
   && !(system.systemd.sockets ? keyveil-sudo-display)
   && !(system.environment.etc ? "keyveil/compositor.json")
   && pkgs.lib.hasSuffix "1100 example.service /run/display" system.systemd.services."keyveil-sudo@".serviceConfig.ExecStart;
 mixed = let both = evaluate { niri = true; credentials = systemTarget; }; in
   !(rejected both) && both.systemd.sockets ? keyveil-sudo-display
   && !(both.systemd.sockets ? keyveil-sudo-input-display)
   && pkgs.lib.hasSuffix "1100 example.service /run/display" both.systemd.services."keyveil-sudo-input@".serviceConfig.ExecStart;
 auto = !(rejected cfg);
}
"#,
    );
}

#[test]
#[ignore = "evaluates NixOS and Home Manager without activating either"]
fn nixos_module_installs_package_without_enabling_authentication_or_user_services() {
    assert_configuration(
        r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 pkgs = project.inputs.nixpkgs.legacyPackages.${builtins.currentSystem};
 evaluate = enable: custom: (project.inputs.nixpkgs.lib.nixosSystem {
  system = builtins.currentSystem;
  modules = [ project.nixosModules.default {
   system.stateVersion = "26.05";
   services.keyveil = { inherit enable; } // pkgs.lib.optionalAttrs custom { package = pkgs.hello; };
  } ];
 }).config;
 base = evaluate false false;
 enabled = evaluate true false;
 custom = evaluate true true;
 hm = project.inputs.home-manager;
 home = (hm.lib.homeManagerConfiguration { inherit pkgs; modules = [ project.homeManagerModules.default {
  home.username = "keyveil-eval";
  home.homeDirectory = "/tmp/keyveil-eval";
  home.stateVersion = "26.05";
  services.keyveil.enable = true;
 } ]; }).config;
 package = project.packages.${builtins.currentSystem}.default;
in {
 disabled = !(builtins.elem package base.environment.systemPackages);
 enabled = builtins.elem package enabled.environment.systemPackages;
 custom = builtins.elem pkgs.hello custom.environment.systemPackages && !(builtins.elem package custom.environment.systemPackages);
 noGlobalUserService = !(enabled.systemd.user.services ? keyveild);
 noSystemService = !(enabled.systemd.services ? keyveild);
 noBrokers = builtins.all (name: !(builtins.hasAttr name enabled.systemd.sockets))
   [ "keyveil-sudo" "keyveil-ai-sudo-source" "keyveil-sudo-input" "keyveil-sudo-source" "keyveil-ssh" "keyveil-gpg" "keyveil-gpg-agent" "keyveil-git" "keyveil-credential-lease" ];
 noAuthChanges = base.security.pam.services.sudo.text == enabled.security.pam.services.sudo.text && base.environment.sessionVariables == enabled.environment.sessionVariables;
 homeService = toString home.xdg.configFile."systemd/user/keyveild.service".source == "${package}/lib/systemd/user/keyveild.service";
 samePackage = home.services.keyveil.package.drvPath == enabled.services.keyveil.package.drvPath;
}
"#,
    );
}
