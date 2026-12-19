//! Check just the distribution unit, without starting or installing it.
use std::{
    fs,
    os::unix::fs::{DirBuilderExt, symlink},
    path::Path,
    process::Command,
};

#[test]
#[ignore = "requires Nix, a built keyveild, and systemd-analyze --user"]
fn packaged_unit_uses_its_own_daemon() {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap();
    let daemon = repo.join("target/debug/keyveild").canonicalize().unwrap();
    let eval = Command::new("nix")
        .current_dir(&repo)
        .args(["eval", "--raw", ".#default.postInstall"])
        .output()
        .unwrap();
    assert!(eval.status.success());
    let phase = String::from_utf8(eval.stdout).unwrap();
    let unit = &phase[phase
        .find("install -Dm644 systemd/keyveild.service")
        .unwrap()..];
    let root = std::env::temp_dir().join(format!("keyveil-unit-{}", std::process::id()));
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    struct Scratch<'a>(&'a Path);
    impl Drop for Scratch<'_> {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(self.0);
        }
    }
    let _scratch = Scratch(&root);
    fs::create_dir(root.join("bin")).unwrap();
    let binary = root.join("bin/keyveild");
    symlink(daemon, &binary).unwrap();
    assert!(
        Command::new("bash")
            .args(["-eu", "-c", unit])
            .current_dir(repo)
            .env("out", &root)
            .status()
            .unwrap()
            .success()
    );
    let path = root.join("lib/systemd/user/keyveild.service");
    let file = fs::read_to_string(&path).unwrap();
    assert!(
        file.lines()
            .any(|line| line == format!("ExecStart={}", binary.display()))
    );
    assert!(
        Command::new("systemd-analyze")
            .args(["--user", "verify"])
            .arg(path)
            .status()
            .unwrap()
            .success()
    );
}
