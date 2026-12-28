use std::process::Command;

#[test]
#[ignore = "evaluates the NixOS broker module without activating a system"]
fn sudo_display_requires_an_explicit_system_session_and_a_dedicated_user() {
    let output = Command::new("nix")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 system = builtins.currentSystem;
 os = enabled: uid: compositorUnit: waylandSocket: let c = (project.inputs.nixpkgs.lib.nixosSystem {
   inherit system;
   modules = [ (import ./nix/nixos.nix { self = project; }) {
     system.stateVersion = "26.05";
     users.users.fixture = { isNormalUser = true; inherit uid; };
     services.keyveil = {
       enable = true;
       sudoBroker = { enable = enabled; user = "fixture"; inherit compositorUnit waylandSocket; };
     };
   } ];
 }).config; in {
   socket = c.systemd.sockets.keyveil-sudo.socketConfig or null;
   listeners = c.systemd.sockets.keyveil-sudo.listenStreams or [];
   service = c.systemd.services."keyveil-sudo@".serviceConfig or null;
   runtime = c.systemd.services."keyveil-sudo@".environment.XDG_RUNTIME_DIR or null;
   account = c.users.users.keyveil-sudo.isSystemUser or false;
   assertions = map (a: a.message) (builtins.filter (a: !a.assertion && builtins.match ".*sudoBroker.*" a.message != null) c.assertions);
 };
in {
 package = toString project.packages.${system}.default;
 disabled = os false 1100 "session.service" "/run/user/1100/wayland-0";
 enabled = os true 1100 "session.service" "/run/user/1100/wayland-0";
 dynamic = os true null "session.service" "/run/user/1100/wayland-0";
 root = os true 0 "session.service" "/run/user/1100/wayland-0";
 badUnit = os true 1100 "../session.service" "/run/user/1100/wayland-0";
 badSocket = os true 1100 "session.service" "wayland-0";
}
"#])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let values: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(values["disabled"]["socket"].is_null());
    assert_eq!(values["disabled"]["account"], false);
    let enabled = &values["enabled"];
    assert_eq!(
        enabled["listeners"],
        serde_json::json!(["/run/keyveil-sudo-1100.sock"])
    );
    assert_eq!(enabled["socket"]["SocketUser"], "fixture");
    assert_eq!(enabled["socket"]["SocketMode"], "0600");
    assert_eq!(enabled["socket"]["Accept"], true);
    assert_eq!(enabled["socket"]["MaxConnections"], 1);
    assert_eq!(enabled["account"], true);
    assert_eq!(enabled["runtime"], "/run/keyveil-sudo");
    assert_eq!(enabled["service"]["User"], "keyveil-sudo");
    assert_eq!(enabled["service"]["RuntimeDirectoryMode"], "0700");
    assert_eq!(enabled["service"]["StandardInput"], "socket");
    assert_eq!(enabled["service"]["ProtectHome"], "read-only");
    assert_eq!(enabled["service"]["RuntimeMaxSec"], 130);
    assert_eq!(enabled["service"]["NoNewPrivileges"], true);
    assert!(enabled["assertions"].as_array().unwrap().is_empty());
    let command = enabled["service"]["ExecStart"].as_str().unwrap();
    assert!(command.contains("sudo-broker 1100 session.service /run/user/1100/wayland-0"));
    for name in ["dynamic", "root", "badUnit", "badSocket"] {
        assert!(
            !values[name]["assertions"].as_array().unwrap().is_empty(),
            "{name}"
        );
    }
}
