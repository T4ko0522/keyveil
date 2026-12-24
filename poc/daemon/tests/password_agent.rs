use std::process::Command;

#[test]
#[ignore = "evaluates NixOS and Home Manager without activating either"]
fn system_password_replies_require_separate_admin_and_desktop_opt_in() {
    let output = Command::new("nix")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(["eval", "--json", "--impure", "--expr", r#"
let
 project = builtins.getFlake ("git+file://" + toString ./.);
 system = builtins.currentSystem;
 pkgs = project.inputs.nixpkgs.legacyPackages.${system};
 os = enable: users: let c = (project.inputs.nixpkgs.lib.nixosSystem {
   inherit system;
   modules = [ project.nixosModules.default {
     system.stateVersion = "26.05";
     services.keyveil = { inherit enable; systemdPasswordAgent.users = users; };
   } ];
 }).config; in {
   socket = c.systemd.sockets.keyveil-systemd-agent.socketConfig or null;
   members = c.users.groups.keyveil-password.members or [];
   command = c.systemd.services."keyveil-systemd-agent@".serviceConfig.ExecStart or null;
 };
 home = enable: wide: let c = (project.inputs.home-manager.lib.homeManagerConfiguration {
   inherit pkgs;
   modules = [ project.homeManagerModules.default {
     home = { username = "tester"; homeDirectory = "/home/tester"; stateVersion = "26.05"; };
     services.keyveil = { inherit enable; systemdPasswordAgent = true; systemdPasswordAgentSystemWide = wide; };
   } ];
 }).config; in builtins.mapAttrs (_: v: v.Service.ExecStart)
   (pkgs.lib.filterAttrs (name: _: pkgs.lib.hasPrefix "keyveil-" name) c.systemd.user.services);
in {
 package = toString project.packages.${system}.default;
 disabled = os false [ "alice" ];
 empty = os true [];
 enabled = os true [ "alice" ];
 off = home false true;
 user = home true false;
 both = home true true;
}
"#]).output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let agent = format!(
        "{}/bin/keyveil-systemd-agent",
        v["package"].as_str().unwrap()
    );
    for name in ["disabled", "empty"] {
        assert_eq!(
            v[name],
            serde_json::json!({"socket": null, "members": [], "command": null})
        );
    }
    let os = &v["enabled"];
    assert_eq!(os["members"], serde_json::json!(["alice"]));
    assert_eq!(os["socket"]["SocketGroup"], "keyveil-password");
    assert_eq!(os["socket"]["SocketMode"], "0660");
    assert_eq!(os["socket"]["Accept"], true);
    assert_eq!(os["command"], format!("{agent} --reply"));
    assert_eq!(v["off"], serde_json::json!({}));
    assert_eq!(
        v["user"],
        serde_json::json!({"keyveil-systemd-agent": [format!("{agent} --user")]})
    );
    assert_eq!(
        v["both"],
        serde_json::json!({
            "keyveil-systemd-agent": [format!("{agent} --user")],
            "keyveil-systemd-agent-system": [format!("{agent} --system")]
        })
    );
}
