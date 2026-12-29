use super::*;

fn config(roles: &str) -> Config {
    serde_json::from_str(&format!(
        r#"{{"uid":1001,"compositor_unit":"desktop.service","wayland_socket":"/run/desktop/wayland-0",{roles}}}"#
    ))
    .unwrap()
}

#[test]
fn ai_sudo_uses_a_private_verifier_separate_from_the_display() {
    let files = generate(&config(r#""ai_sudo":true"#), "").files;
    let socket = &files["/etc/systemd/system/keyveil-sudo.socket"];
    assert!(socket.contains("ListenStream=/run/keyveil-sudo-1001.sock\n"));
    assert!(socket.contains("SocketUser=1001\nSocketMode=0600\n"));
    assert!(socket.contains("Accept=yes\n"));
    assert!(socket.contains("MaxConnections=1\n"));
    assert!(socket.contains("[Install]\nWantedBy=sockets.target\n"));

    let service = &files["/etc/systemd/system/keyveil-sudo@.service"];
    assert!(service.contains("User=keyveil-sudo\n"));
    assert!(service.contains("RuntimeDirectory=keyveil-sudo\nRuntimeDirectoryMode=0700\n"));
    assert!(service.contains("ExecStart=/opt/keyveil/bin/keyveil sudo-broker 1001 desktop.service /run/desktop/wayland-0\n"));
    assert!(service.contains("CapabilityBoundingSet=\n"));
    assert!(!service.contains("CAP_"));
    assert!(service.contains("Requires=keyveil-ai-sudo-source.socket\n"));
    assert!(service.contains("After=keyveil-ai-sudo-source.socket\n"));
    assert!(files["/etc/sysusers.d/keyveil.conf"].contains("u keyveil-sudo "));
    assert!(!files["/etc/sysusers.d/keyveil.conf"].contains("keyveil-ai-sudo-source"));

    let source = &files["/etc/systemd/system/keyveil-ai-sudo-source.socket"];
    assert!(source.contains("ListenStream=/run/keyveil-ai-sudo-source.sock\n"));
    assert!(source.contains("SocketUser=keyveil-sudo\nSocketMode=0600\n"));
    assert!(source.contains("Accept=yes\n"));
    let verifier = &files["/etc/systemd/system/keyveil-ai-sudo-source@.service"];
    assert!(verifier.contains("DynamicUser=yes\nUser=keyveil-ai-sudo-source\n"));
    assert!(
        verifier.contains("ExecStart=/opt/keyveil/bin/keyveil-sudo-source 1001 /usr/bin/sudo ai\n")
    );
    assert!(verifier.contains("AmbientCapabilities=CAP_SYS_PTRACE CAP_DAC_READ_SEARCH\n"));
    assert!(!verifier.contains("wayland-0"));
    assert!(!verifier.contains("display-connect"));
}

const PROXY: &str = "/usr/lib/systemd/systemd-socket-proxyd";

#[test]
fn askpass_separates_the_privileged_pipe_check_from_the_display() {
    let files = generate(&config(r#""sudo":true"#), PROXY).files;
    let users = &files["/etc/sysusers.d/keyveil.conf"];
    assert!(users.contains("m keyveil-sudo-input keyveil-input-clients\n"));
    assert!(!users.contains("keyveil-sudo-source"));
    assert!(
        files["/etc/tmpfiles.d/keyveil.conf"]
            .contains("d /run/keyveil-sudo-input 0700 keyveil-sudo-input keyveil-sudo-input -\n")
    );
    let proxy = &files["/etc/systemd/system/keyveil-credential-lease.service"];
    assert!(proxy.contains("User=1001\n"));
    assert!(proxy.contains(
        "ExecStart=/usr/lib/systemd/systemd-socket-proxyd /run/user/1001/keyveil/daemon.sock\n"
    ));
    let input = &files["/etc/systemd/system/keyveil-sudo-input@.service"];
    assert!(input.contains("User=keyveil-sudo-input\n"));
    assert!(input.contains("keyveil-sudo-source.socket"));
    assert!(!input.contains("CAP_"));
    let verifier = &files["/etc/systemd/system/keyveil-sudo-source@.service"];
    assert!(verifier.contains("DynamicUser=yes\n"));
    assert!(
        verifier.contains("ExecStart=/opt/keyveil/bin/keyveil-sudo-source 1001 /usr/bin/sudo\n")
    );
    assert!(verifier.contains("AmbientCapabilities=CAP_SYS_PTRACE CAP_DAC_READ_SEARCH\n"));
    assert!(!verifier.contains("wayland-0"));
    assert!(!files.contains_key("/etc/systemd/system/keyveil-sudo.socket"));
}

fn all() -> BTreeMap<String, String> {
    generate(
        &config(
            r#""ai_sudo":true,"sudo":true,"openpgp":true,
            "ssh":{"keys":["main"],"destinations":{}},
            "git":{"repositories":["https://example.org/project.git"],"ca_file":"/etc/ssl/certs/ca-certificates.crt"}"#,
        ),
        PROXY,
    ).files
}

fn user_display(placement: &str) -> Config {
    let input = serde_json::json!({
        "uid": 1001,
        "user_compositor": {"executable": "/usr/bin/desktop", "placement": placement},
        "ai_sudo": true, "sudo": true, "openpgp": true,
        "ssh": {"keys": ["main"], "destinations": {}},
        "git": {"repositories": ["https://example.org/project.git"], "ca_file": "/etc/ssl/ca.crt"},
    });
    Config::read(input.to_string().as_bytes()).unwrap()
}

#[test]
fn only_the_selected_broker_can_request_an_unprivileged_display_connection() {
    for placement in ["session", "user-manager"] {
        let config = user_display(placement);
        let receipt = serde_json::to_vec(&config).unwrap();
        let restored = Config::read(&receipt[..]).unwrap();
        let plan = crate::plan::Plan::new(&restored, PROXY).unwrap();
        let profile: serde_json::Value =
            serde_json::from_str(&plan.text["/etc/keyveil/compositor.json"]).unwrap();
        assert_eq!(
            profile,
            serde_json::json!({
                "executable": "/usr/bin/desktop", "placement": placement, "trust": "root-managed"
            })
        );
        for role in ["sudo", "sudo-input", "gpg", "ssh", "git"] {
            let name = format!("keyveil-{role}");
            let endpoint = format!("/run/{name}-display.sock");
            let unit = format!("/etc/systemd/system/{name}");
            let socket = &plan.text[&format!("{unit}-display.socket")];
            assert!(socket.contains(&format!(
                "ListenStream={endpoint}\nSocketUser={name}\nSocketMode=0600\nAccept=yes\n"
            )));
            let connector = &plan.text[&format!("{unit}-display@.service")];
            for line in [
                "User=1001",
                "ExecStart=/opt/keyveil/bin/keyveil-display-connect 1001",
                "StandardInput=socket",
                "NoNewPrivileges=yes",
                "CapabilityBoundingSet=",
                "AmbientCapabilities=",
                "RuntimeMaxSec=3",
                "RestrictAddressFamilies=AF_UNIX",
                "ProcSubset=pid",
                "InaccessiblePaths=-/home -/root",
            ] {
                assert!(
                    connector.lines().any(|entry| entry == line),
                    "{name}: {line}"
                );
            }
            let broker = &plan.text[&format!("{unit}@.service")];
            assert!(broker.contains(&format!(" 1001 user/{placement} {endpoint}\n")));
            for key in ["Requires=", "After="] {
                assert!(
                    broker
                        .lines()
                        .any(|s| s.starts_with(key)
                            && s.ends_with(&format!("{name}-display.socket")))
                );
            }
            assert!(!broker.contains("/usr/bin/desktop"));
        }
    }
}

#[test]
fn key_stores_agents_and_git_requests_are_isolated() {
    let files = all();
    let dirs = &files["/etc/tmpfiles.d/keyveil.conf"];
    for (role, home) in [
        ("keyveil-ssh", "/var/lib/keyveil-ssh"),
        ("keyveil-gpg", "/var/lib/keyveil-gpg"),
    ] {
        assert!(dirs.contains(&format!("d {home} 0700 {role} {role} -\n")));
        assert!(files["/etc/sysusers.d/keyveil.conf"].contains(&format!("u {role} - - {home}\n")));
        let agent = &files[&format!("/etc/systemd/system/{role}-agent.service")];
        assert!(agent.contains(&format!("User={role}\n")));
        let broker = &files[&format!("/etc/systemd/system/{role}@.service")];
        assert!(broker.contains(&format!(
            "Requires=keyveil-credential-lease.socket {role}-agent.service\n"
        )));
        assert!(broker.contains(
            "Environment=KEYVEIL_FONT=/opt/keyveil/share/fonts/IBMPlexSansJP-Regular.ttf\n"
        ));
    }
    assert!(dirs.contains("d /var/lib/keyveil-ssh/keys 0700 keyveil-ssh keyveil-ssh -\n"));
    let gpg = &files["/etc/keyveil/gpg-agent.conf"];
    assert!(gpg.contains("pinentry-program /opt/keyveil/bin/keyveil-pinentry\n"));
    assert!(gpg.contains("no-allow-loopback-pinentry\n"));
    let git = &files["/etc/systemd/system/keyveil-git@.service"];
    assert!(git.contains("RuntimeDirectory=keyveil-git/%i\nRuntimeDirectoryMode=0700\n"));
    assert!(git.contains("RestrictAddressFamilies=AF_UNIX AF_INET AF_INET6 AF_NETLINK\n"));
}

#[test]
#[ignore = "requires systemd-analyze and systemd-sysusers"]
fn systemd_accepts_the_combined_configuration() {
    verify(all());
    verify(generate(&user_display("user-manager"), PROXY).files);
}

fn verify(files: BTreeMap<String, String>) {
    use std::{fs, os::unix::fs::PermissionsExt, process::Command};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let system = root.join("etc/systemd/system");
    fs::create_dir_all(&system).unwrap();
    for target in ["basic", "sysinit", "sockets", "shutdown"] {
        fs::write(system.join(format!("{target}.target")), "[Unit]\n").unwrap();
    }
    let mut verify = Command::new("systemd-analyze");
    verify.arg("--root").arg(root).args([
        "--man=no",
        "--generators=no",
        "--recursive-errors=no",
        "verify",
    ]);
    for (path, input) in files {
        let file = root.join(path.strip_prefix('/').unwrap());
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, &input).unwrap();
        if file.starts_with(&system) {
            verify.arg(file.file_name().unwrap());
        }
        // Supply executable placeholders in the private verification root.
        for command in input.lines().filter_map(|line| {
            line.strip_prefix("ExecStart=")
                .or_else(|| line.strip_prefix("ExecStartPre="))
        }) {
            let binary = root.join(
                command
                    .split_whitespace()
                    .next()
                    .unwrap()
                    .strip_prefix('/')
                    .unwrap(),
            );
            fs::create_dir_all(binary.parent().unwrap()).unwrap();
            fs::write(&binary, "").unwrap();
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let output = verify.output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let users = Command::new("systemd-sysusers")
        .arg("--root")
        .arg(root)
        .args(["--dry-run", "keyveil.conf"])
        .output()
        .unwrap();
    assert!(users.status.success(), "{users:?}");
}
