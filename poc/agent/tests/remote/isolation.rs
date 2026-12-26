//! Re-executes exactly one SSH observation in disposable user, PID, mount and
//! network namespaces. Only Nix store programs and the test binary are exposed.
use std::{
    fs,
    os::unix::fs::DirBuilderExt,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

const MARKER: &str = "keyveil isolated SSH fixture\n";
fn guest_marker_valid(executable: &Path, marker: Option<&str>) -> bool {
    executable == Path::new("/remote-test") && marker == Some(MARKER)
}
pub(super) fn require_guest() {
    let current = std::env::current_exe().unwrap();
    let marker = fs::read_to_string("/etc/keyveil-ssh-isolated").ok();
    assert!(
        guest_marker_valid(&current, marker.as_deref()),
        "SSH fixture requires bubblewrap isolation"
    );
}

// true: the child completed the observation; false: execute its body in the guest.
// No fallback to running sshd against the host account is permitted.
pub(super) fn run(test: &str) -> bool {
    let current = std::env::current_exe().unwrap();
    let marker = fs::read_to_string("/etc/keyveil-ssh-isolated").ok();
    if guest_marker_valid(&current, marker.as_deref()) {
        return false;
    }
    let uid = numeric_id("-u");
    let gid = numeric_id("-g");
    assert_ne!(uid, 0, "SSH fixture must be launched by a non-root user");
    let bash = store_tool(super::executable("bash"));
    let rustc = store_tool(
        std::env::var_os("RUSTC")
            .map(PathBuf::from)
            .unwrap_or_else(|| super::executable("rustc")),
    );
    let tools = ["ssh", "sshd", "ssh-keygen", "id", "getent", "cc"];
    let directories: Vec<_> = tools
        .iter()
        .map(|name| {
            store_tool(super::executable(name))
                .parent()
                .unwrap()
                .to_owned()
        })
        .chain(std::iter::once(bash.parent().unwrap().to_owned()))
        .collect();
    let search_path = std::env::join_paths(directories).unwrap();
    let stage = Stage::new();
    let etc = stage.0.join("etc");
    fs::create_dir(&etc).unwrap();
    fs::write(
        etc.join("passwd"),
        format!(
            "fixture:x:{uid}:{gid}:SSH fixture:/home/fixture:{}\n",
            bash.display()
        ),
    )
    .unwrap();
    fs::write(etc.join("group"), format!("fixture:x:{gid}:\n")).unwrap();
    fs::write(
        etc.join("nsswitch.conf"),
        "passwd: files\ngroup: files\nhosts: files\n",
    )
    .unwrap();
    fs::write(etc.join("keyveil-ssh-isolated"), MARKER).unwrap();
    let output = Command::new(super::executable("bwrap"))
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--clearenv",
            "--ro-bind",
            "/nix/store",
            "/nix/store",
            "--ro-bind",
        ])
        .arg(&etc)
        .arg("/etc")
        .arg("--ro-bind")
        .arg(&current)
        .arg("/remote-test")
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
            "/bin",
            "--symlink",
        ])
        .arg(bash)
        .arg("/bin/sh")
        .args(["--setenv", "HOME", "/home/fixture", "--setenv", "PATH"])
        .arg(search_path)
        .args(["--setenv", "RUSTC"])
        .arg(rustc)
        .args([
            "--chdir",
            "/tmp",
            "--",
            "/remote-test",
            "--ignored",
            "--exact",
        ])
        .arg(format!("remote::{test}"))
        .args(["--test-threads=1", "--nocapture"])
        .output()
        .expect("bubblewrap required; SSH is never run without isolation");
    assert!(
        output.status.success() && one_test_passed(&String::from_utf8_lossy(&output.stdout)),
        "isolated SSH observation failed:\n{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    true
}
fn numeric_id(flag: &str) -> u32 {
    let output = Command::new(super::executable("id"))
        .arg(flag)
        .output()
        .unwrap();
    assert!(output.status.success());
    String::from_utf8(output.stdout)
        .unwrap()
        .trim()
        .parse()
        .unwrap()
}
fn store_tool(path: PathBuf) -> PathBuf {
    let path = fs::canonicalize(path).unwrap();
    assert!(
        path.starts_with("/nix/store"),
        "SSH isolation requires Nix store tools"
    );
    path
}
struct Stage(PathBuf);
impl Stage {
    fn new() -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "keyveil-ssh-isolation-{}-{nonce}",
            std::process::id()
        ));
        fs::DirBuilder::new().mode(0o700).create(&path).unwrap();
        Self(path)
    }
}
impl Drop for Stage {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[test]
fn guest_requires_both_private_mount_marker_and_relocated_binary() {
    assert!(!guest_marker_valid(Path::new("/host/test"), Some(MARKER)));
    assert!(!guest_marker_valid(Path::new("/remote-test"), None));
    assert!(guest_marker_valid(Path::new("/remote-test"), Some(MARKER)));
}
fn one_test_passed(stdout: &str) -> bool {
    stdout
        .lines()
        .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;"))
}
#[test]
fn child_success_requires_one_executed_test() {
    assert!(!one_test_passed(
        "test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 8 filtered out; finished in 0.00s\n"
    ));
    assert!(!one_test_passed(
        "test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 7 filtered out; finished in 0.00s\n"
    ));
    assert!(one_test_passed(
        "test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 7 filtered out; finished in 0.00s\n"
    ));
}
