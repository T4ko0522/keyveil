//! Standalone test for an isolated systemd VM booted with keyveil.disposable=services.
//! Provide /root/Keyveil.AppImage, desktop UIDs 1000 and 1001 and the host dependencies.
//! Compile with rustc --edition 2024 --test and run with --ignored in the guest.
use std::{
    fs,
    io::Write,
    os::unix::{
        fs::{FileTypeExt, MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::Path,
    process::{Command, Output},
};

const IMAGE: &str = "/root/Keyveil.AppImage";
const CONFIG: &str = "/root/keyveil.json";
const ROLES: [&str; 5] = ["sudo", "sudo-input", "gpg", "ssh", "git"];

fn services(args: &[&str]) -> Output {
    Command::new(IMAGE)
        .env("APPIMAGE_EXTRACT_AND_RUN", "1")
        .arg("services")
        .args(args)
        .output()
        .unwrap()
}

fn check_preflight() {
    let unit = "/etc/systemd/system/keyveil-sudo.socket";
    fs::set_permissions(CONFIG, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(!services(&["install", CONFIG]).status.success());
    assert!(!Path::new("/opt/keyveil").exists());
    fs::set_permissions(CONFIG, fs::Permissions::from_mode(0o600)).unwrap();

    fs::File::create_new(unit)
        .unwrap()
        .write_all(b"# administrator-owned\n")
        .unwrap();
    assert!(!services(&["install", CONFIG]).status.success());
    assert_eq!(fs::read(unit).unwrap(), b"# administrator-owned\n");
    assert!(!Path::new("/opt/keyveil").exists());
    assert!(!Path::new("/etc/sysusers.d/keyveil.conf").exists());
    fs::remove_file(unit).unwrap();

    // The payload is staged before the generated policies. Reject this unsafe
    // parent without leaving the previously copied native binaries behind.
    let config_dir = Path::new("/etc/keyveil");
    fs::create_dir(config_dir).unwrap();
    fs::set_permissions(config_dir, fs::Permissions::from_mode(0o777)).unwrap();
    let failed = services(&["install", CONFIG]);
    assert!(!failed.status.success(), "{failed:?}");
    assert!(!Path::new("/opt/keyveil").exists());
    assert_eq!(fs::metadata(config_dir).unwrap().mode() & 0o777, 0o777);
    fs::remove_dir(config_dir).unwrap();
}

fn check_reassignment_denied() {
    let second_user = Command::new("/usr/bin/getent")
        .args(["passwd", "1001"])
        .output()
        .unwrap();
    assert!(
        second_user.status.success(),
        "requires a second desktop user"
    );
    let original = fs::read_to_string(CONFIG).unwrap();
    fs::write(CONFIG, original.replace(r#""uid":1000"#, r#""uid":1001"#)).unwrap();
    let reassignment = services(&["install", CONFIG]);
    assert!(!reassignment.status.success(), "{reassignment:?}");
    assert!(!Path::new("/run/keyveil-gpg-1001.sock").exists());
    fs::write(CONFIG, original).unwrap();
}

fn check_modified_policy_preserved() {
    let policy = "/etc/keyveil/git.json";
    let original = fs::read_to_string(policy).unwrap();
    let changed = format!("{original}\n");
    fs::write(policy, &changed).unwrap();
    let uninstall = services(&["uninstall"]);
    assert!(!uninstall.status.success(), "{uninstall:?}");
    assert_eq!(fs::read_to_string(policy).unwrap(), changed);
    assert!(Path::new("/run/keyveil-git-1000.sock").exists());
    fs::write(policy, original).unwrap();
}

fn check_single_route() {
    let original = fs::read_to_string(CONFIG).unwrap();
    for (option, selected) in [("ai_sudo", "sudo"), ("sudo", "sudo-input")] {
        let config = format!(
            r#"{{"uid":1000,"compositor_unit":"desktop.service",
                "wayland_socket":"/run/absent/wayland-0","{option}":true}}"#
        );
        fs::write(CONFIG, config).unwrap();
        let install = services(&["install", CONFIG]);
        assert!(install.status.success(), "{option}: {install:?}");
        for role in ROLES {
            let socket = format!("/run/keyveil-{role}-1000.sock");
            assert_eq!(Path::new(&socket).exists(), role == selected, "{socket}");
        }
        for (private, route) in [
            ("credential-lease", "sudo"),
            ("sudo-source", "sudo"),
            ("ai-sudo-source", "ai_sudo"),
        ] {
            let socket = format!("/run/keyveil-{private}.sock");
            assert_eq!(Path::new(&socket).exists(), option == route, "{socket}");
        }
        let uninstall = services(&["uninstall"]);
        assert!(uninstall.status.success(), "{option}: {uninstall:?}");
        assert!(!Path::new(&format!("/run/keyveil-{selected}-1000.sock")).exists());
        assert!(!Path::new("/run/keyveil-ai-sudo-source.sock").exists());
    }
    fs::write(CONFIG, original).unwrap();
}

fn desktop_cli(args: &[&str]) -> String {
    let out = Command::new("/opt/keyveil/bin/keyveil")
        .args(args)
        .uid(1000)
        .gid(1000)
        .current_dir("/")
        .output()
        .unwrap();
    assert!(out.status.success(), "{args:?}: {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

fn check_native_clients() {
    for name in [
        "keyveil",
        "keyveild",
        "keyveil-ai-askpass",
        "keyveil-sudo-source",
    ] {
        let binary = fs::symlink_metadata(format!("/opt/keyveil/bin/{name}")).unwrap();
        assert!(binary.is_file());
        assert_eq!(binary.uid(), 0);
        assert_eq!(binary.mode() & 0o777, 0o755);
    }
    let unit = desktop_cli(&["export", "systemd"]);
    assert!(unit.contains("ExecStart=\"/opt/keyveil/bin/keyveild\"\n"));
    for setting in [
        "NoNewPrivileges=true",
        "RestrictAddressFamilies=AF_UNIX",
        "RestrictNamespaces=yes",
        "SystemCallFilter=@system-service",
        "SystemCallFilter=~ptrace process_vm_readv process_vm_writev pidfd_getfd",
    ] {
        assert!(unit.lines().any(|line| line == setting), "{setting}");
    }
    for directive in [
        "PrivateTmp=",
        "ProtectSystem=",
        "ProtectHome=",
        "PrivateUsers=",
    ] {
        assert!(!unit.contains(directive), "{directive}");
    }
    assert!(unit.lines().any(|line| {
        line.starts_with("ExecReload=")
            && line.ends_with(" -- \"/opt/keyveil/bin/keyveild\" --restart-when-idle $MAINPID")
    }));
    let report = desktop_cli(&["integrations", "--json"]);
    for name in ["sudo.ai", "sudo", "gpg", "ssh", "git"] {
        assert!(
            report.contains(&format!(r#""{name}.broker":"socket""#)),
            "{report}"
        );
    }
}

fn require_disposable_guest() {
    assert!(
        fs::read_to_string("/proc/cmdline")
            .unwrap()
            .split_ascii_whitespace()
            .any(|arg| arg == "keyveil.disposable=services")
    );
    assert_eq!(
        fs::read_to_string("/proc/1/comm").unwrap().trim(),
        "systemd"
    );
    assert!(
        Command::new("/usr/bin/systemd-detect-virt")
            .arg("--vm")
            .status()
            .unwrap()
            .success()
    );
    assert!(!Path::new("/opt/keyveil").exists());
    assert!(!Path::new("/var/lib/keyveil-gpg").exists());
}

const SYSTEM_DISPLAY: &str =
    r#""compositor_unit":"desktop.service","wayland_socket":"/run/absent/wayland-0""#;

fn all_routes(display: &str) -> String {
    r#"{
        "uid":1000, DISPLAY,
        "ai_sudo":true, "sudo":true, "openpgp":true,
        "ssh":{"keys":["main"],"destinations":{}},
        "git":{"repositories":["https://example.org/a.git"],
               "ca_file":"/etc/ssl/certs/ca-certificates.crt"}
    }"#
    .replace("DISPLAY", display)
}

fn check_sockets() {
    for role in ROLES {
        let meta = fs::symlink_metadata(format!("/run/keyveil-{role}-1000.sock")).unwrap();
        assert!(meta.file_type().is_socket());
        assert_eq!(meta.uid(), 1000);
        assert_eq!(meta.mode() & 0o777, 0o600);
        let link = format!("/etc/systemd/system/sockets.target.wants/keyveil-{role}.socket");
        assert!(Path::new(&link).is_file(), "{link}");
    }
}

fn check_user_display_installation() {
    let config = all_routes(
        r#""user_compositor":{"executable":"/usr/bin/true","placement":"user-manager"}"#,
    );
    fs::write(CONFIG, config).unwrap();
    let install = services(&["install", CONFIG]);
    assert!(install.status.success(), "{install:?}");
    check_sockets();
    for role in ROLES {
        let identity = Command::new("/usr/bin/id")
            .args(["-u", &format!("keyveil-{role}")])
            .output()
            .unwrap();
        assert!(identity.status.success());
        let uid: u32 = String::from_utf8(identity.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let meta = fs::symlink_metadata(format!("/run/keyveil-{role}-display.sock")).unwrap();
        assert!(meta.file_type().is_socket());
        assert_eq!((meta.uid(), meta.mode() & 0o777), (uid, 0o600));
        let unit =
            fs::read_to_string(format!("/etc/systemd/system/keyveil-{role}@.service")).unwrap();
        assert!(unit.contains(&format!(
            "user/user-manager /run/keyveil-{role}-display.sock\n"
        )));
    }
    let uninstall = services(&["uninstall"]);
    assert!(uninstall.status.success(), "{uninstall:?}");
    for role in ROLES {
        assert!(!Path::new(&format!("/run/keyveil-{role}-display.sock")).exists());
    }
    assert!(!Path::new("/etc/keyveil/compositor.json").exists());
    assert!(!Path::new("/opt/keyveil/bin/keyveil-display-connect").exists());
    fs::write(CONFIG, all_routes(SYSTEM_DISPLAY)).unwrap();
}

fn check_gpg_without_display() {
    let client = "/opt/keyveil-gpg";
    fs::File::create_new(client).unwrap();
    fs::copy(IMAGE, client).unwrap();
    fs::set_permissions(client, fs::Permissions::from_mode(0o755)).unwrap();
    let denied = Command::new(client)
        .env("APPIMAGE_EXTRACT_AND_RUN", "1")
        .env("HOME", "/tmp")
        .arg("--decrypt")
        .uid(1000)
        .gid(1000)
        .current_dir("/")
        .output()
        .unwrap();
    assert_eq!(denied.status.code(), Some(1), "{denied:?}");
    assert!(denied.stdout.is_empty());
    let accepted = Command::new("/usr/bin/systemctl")
        .args([
            "show",
            "--property=NAccepted",
            "--value",
            "keyveil-gpg.socket",
        ])
        .output()
        .unwrap();
    assert_eq!(accepted.stdout, b"1\n", "{accepted:?}");
}

#[test]
#[ignore = "installs system services in a disposable VM only"]
fn appimage_installs_and_removes_protected_services() {
    require_disposable_guest();
    fs::File::create_new(CONFIG)
        .unwrap()
        .write_all(all_routes(SYSTEM_DISPLAY).as_bytes())
        .unwrap();
    check_preflight();
    check_single_route();
    let existing = Path::new("/opt/keyveil/share");
    fs::create_dir_all(existing).unwrap();
    let inode = fs::metadata(existing).unwrap().ino();
    let install = services(&["install", CONFIG]);
    assert!(install.status.success(), "{install:?}");
    check_sockets();
    check_native_clients();
    check_gpg_without_display();

    let marker = "/var/lib/keyveil-gpg/fixture";
    fs::write(marker, b"retain").unwrap();
    check_modified_policy_preserved();
    let uninstall = services(&["uninstall"]);
    assert!(uninstall.status.success(), "{uninstall:?}");
    for role in ROLES {
        assert!(!Path::new(&format!("/run/keyveil-{role}-1000.sock")).exists());
        assert!(!Path::new(&format!("/etc/systemd/system/keyveil-{role}.socket")).exists());
        let link = format!("/etc/systemd/system/sockets.target.wants/keyveil-{role}.socket");
        assert!(!Path::new(&link).is_symlink(), "{link}");
    }
    assert!(!Path::new("/opt/keyveil/bin/keyveil").exists());
    assert!(!Path::new("/opt/keyveil/bin/keyveild").exists());
    assert_eq!(fs::metadata(existing).unwrap().ino(), inode);
    assert_eq!(fs::read(marker).unwrap(), b"retain");

    // The dedicated accounts and key storage outlive the service definitions.
    let owner = fs::metadata("/var/lib/keyveil-gpg").unwrap().uid();
    assert_ne!(owner, 0);
    assert_ne!(owner, 1000);
    check_reassignment_denied();
    check_user_display_installation();
    let reinstall = services(&["install", CONFIG]);
    assert!(reinstall.status.success(), "{reinstall:?}");
    assert_eq!(fs::metadata("/var/lib/keyveil-gpg").unwrap().uid(), owner);
    assert!(Path::new("/run/keyveil-gpg-1000.sock").exists());
    let uninstall = services(&["uninstall"]);
    assert!(uninstall.status.success(), "{uninstall:?}");
    assert!(!Path::new("/run/keyveil-gpg-1000.sock").exists());
    assert_eq!(fs::metadata(existing).unwrap().ino(), inode);
    assert_eq!(fs::read(marker).unwrap(), b"retain");
}
