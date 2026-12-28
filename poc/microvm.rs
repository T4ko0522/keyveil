use std::{
    ffi::OsStr,
    fs,
    path::Path,
    process::{Command, Stdio},
};

// Suites that build the probe inside Nix do not stage host executables.
#[allow(dead_code)]
pub fn stage(probe: &str, names: &[&str]) -> tempfile::TempDir {
    let inputs = tempfile::tempdir().unwrap();
    let debug = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug");
    for (name, source) in std::iter::once(("microvm", Path::new(probe).to_owned()))
        .chain(names.iter().map(|name| (*name, debug.join(name))))
    {
        let result = Command::new("strip")
            .arg("-o")
            .arg(inputs.path().join(Path::new(name).file_name().unwrap()))
            .arg(source)
            .status()
            .unwrap();
        assert!(result.success(), "cannot stage {name}");
    }
    inputs
}

pub fn run(definition: &str, arguments: &[&OsStr]) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let build = Command::new("nix")
        .current_dir(root)
        .args([
            "build",
            "--impure",
            "--no-link",
            "--print-out-paths",
            "--max-jobs",
            "2",
            "--cores",
            "2",
            "--file",
            definition,
        ])
        .args(arguments)
        .stderr(Stdio::inherit())
        .output()
        .unwrap();
    assert!(build.status.success(), "microVM build failed");
    let output = String::from_utf8(build.stdout).unwrap();
    let runner = Path::new(output.trim()).join("bin/microvm-run");
    assert!(
        runner.starts_with("/nix/store") && runner.is_file(),
        "microVM runner missing"
    );
    let scratch = tempfile::tempdir().unwrap();
    let serial = fs::File::create(scratch.path().join("serial")).unwrap();
    let guest = Command::new("timeout")
        .args(["--kill-after=5", "240"])
        .arg(runner)
        .current_dir(scratch.path())
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .stdin(Stdio::null())
        .stdout(serial.try_clone().unwrap())
        .stderr(serial)
        .status()
        .unwrap();
    assert!(guest.success(), "microVM exit {guest}");
    String::from_utf8_lossy(&fs::read(scratch.path().join("serial")).unwrap()).into_owned()
}

pub fn has_marker(serial: &str, expected: &str) -> bool {
    serial
        .lines()
        .any(|line| line.rsplit_once(": ").map_or(line, |(_, event)| event) == expected)
}

#[test]
fn poweroff_or_partial_output_does_not_confirm_completion() {
    assert!(!has_marker("systemd: Powering off", "KEYVEIL_VM_SUCCESS"));
    assert!(!has_marker(
        "probe: KEYVEIL_VM_SUCCESS extra",
        "KEYVEIL_VM_SUCCESS"
    ));
    assert!(has_marker(
        "[ 4.0] probe[5]: KEYVEIL_VM_SUCCESS\r\n",
        "KEYVEIL_VM_SUCCESS"
    ));
}
