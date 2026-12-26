//! Opt-in test with a private network, compositor and synthetic credentials.
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

struct Fixture(PathBuf);
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
#[ignore = "requires OpenVPN, Sway and bubblewrap"]
fn static_challenge_with_real_askpass() {
    use std::os::unix::fs::DirBuilderExt;
    let dir = env::temp_dir().join(format!("keyveil-openvpn-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&dir).unwrap();
    let fixture = Fixture(dir);
    fs::write(fixture.0.join("session.conf"), r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth><policy context="default"><allow send_destination="*"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#).unwrap();
    fs::write(
        fixture.0.join("machine-id"),
        "00000000000000000000000000000000\n",
    )
    .unwrap();
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(&fixture.0).unwrap();
    let uid = meta.uid();
    let gid = meta.gid();
    fs::write(
        fixture.0.join("passwd"),
        format!("fixture:x:{uid}:{gid}:Fixture:/home:/bin/false\n"),
    )
    .unwrap();
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let find = |name: &str| {
        env::split_paths(&env::var_os("PATH").unwrap())
            .map(|p| p.join(name))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("{name} is required"))
            .canonicalize()
            .unwrap()
    };
    let cert = env::var_os("NIX_SSL_CERT_FILE")
        .or_else(|| env::var_os("SSL_CERT_FILE"))
        .expect("NIX_SSL_CERT_FILE or SSL_CERT_FILE is required");
    let driver = env::var_os("VK_DRIVER_FILES").expect("VK_DRIVER_FILES is required");
    let mut cmd = Command::new(find("bwrap"));
    cmd.args([
        "--unshare-all",
        "--die-with-parent",
        "--clearenv",
        "--ro-bind",
        "/nix/store",
        "/nix/store",
    ])
    .arg("--ro-bind")
    .arg(env!("CARGO_BIN_EXE_wayland"))
    .arg("/probe")
    .arg("--ro-bind")
    .arg(root.join("target/debug/keyveil-ssh-askpass"))
    .arg("/askpass")
    .arg("--ro-bind")
    .arg(root.join("target/debug/keyveild"))
    .arg("/daemon")
    .arg("--ro-bind")
    .arg(cert)
    .arg("/ca.crt")
    .arg("--ro-bind")
    .arg(fixture.0.join("session.conf"))
    .arg("/etc/dbus-1/session.conf")
    .arg("--ro-bind")
    .arg(fixture.0.join("machine-id"))
    .arg("/etc/machine-id")
    .arg("--ro-bind")
    .arg(fixture.0.join("passwd"))
    .arg("/etc/passwd")
    .args([
        "--proc", "/proc", "--dev", "/dev", "--tmpfs", "/tmp", "--dir", "/home",
    ])
    .args(["--setenv", "HOME", "/home"])
    .arg("--setenv")
    .arg("HOST_NET")
    .arg(fs::read_link("/proc/self/ns/net").unwrap())
    .arg("--setenv")
    .arg("VK_DRIVER_FILES")
    .arg(driver);
    for name in [
        "PATH",
        "LD_LIBRARY_PATH",
        "KEYVEIL_FONT",
        "KEYVEIL_CODE_FONT",
    ] {
        cmd.arg("--setenv")
            .arg(name)
            .arg(env::var_os(name).expect(name));
    }
    let output = cmd
        .arg("--")
        .arg("/probe")
        .arg("/askpass")
        .arg("--openvpn")
        .arg("/daemon")
        .arg(find("openvpn"))
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let text = String::from_utf8(output.stdout).unwrap();
    for mode in ["cancel", "lock", "answer"] {
        assert!(text.contains(&format!("KEYVEIL_APPLICATION openvpn challenge {mode}=ok")));
    }
}
