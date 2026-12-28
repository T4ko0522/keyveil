//! Run only in a disposable installation without any system broker.
use std::{
    fs,
    io::Write,
    os::unix::fs::symlink,
    path::Path,
    process::{Command, Stdio},
};

pub const CLIENTS: &[&str] = &[
    "keyveil",
    "keyveild",
    "keyveil-gpg",
    "keyveil-ssh-keygen",
    "keyveil-pinentry",
    "keyveil-ssh",
    "keyveil-ssh-add",
    "git-remote-keyveil",
    "keyveil-ssh-askpass",
    "keyveil-git-askpass",
    "keyveil-sudo-askpass",
];

pub fn verify(bin: &Path, home: &Path) {
    assert!(
        !fs::read_dir("/run").unwrap().any(|entry| {
            let name = entry.unwrap().file_name();
            let name = name.to_string_lossy();
            name.starts_with("keyveil-") && name.ends_with(".sock")
        }),
        "requires a disposable host without Keyveil sockets"
    );
    let run = |name: &str, args: &[&str], input: &[u8]| {
        let mut child = Command::new(bin.join(name))
            .args(args)
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", home)
            .env("XDG_RUNTIME_DIR", home)
            .env("APPIMAGE_EXTRACT_AND_RUN", "1")
            .current_dir(home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap_or_else(|_| panic!("could not launch {name}"));
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    };
    let report = run("keyveil", &["integrations", "--json"], b"");
    assert!(report.status.success());
    let report = String::from_utf8(report.stdout).unwrap();
    for name in ["sudo.ai", "sudo", "gpg", "ssh", "git"] {
        assert!(
            report.contains(&format!(r#""{name}.broker":"unavailable""#)),
            "{name}"
        );
    }
    for (name, args, code) in [
        (
            "keyveil",
            &["sudo", "--impact", "test", "--", "/bin/true"][..],
            1,
        ),
        ("keyveil-ssh", &["fixture"], 255),
        ("keyveil-ssh-add", &["fixture"], 1),
        (
            "keyveil-ssh-keygen",
            &["-Y", "sign", "-n", "git", "-f", "fixture"],
            1,
        ),
        ("keyveil-gpg", &["--decrypt"], 1),
        ("keyveil-gpg", &["--detach-sign"], 1),
        ("keyveil-sudo-askpass", &["Password:"], 1),
        ("keyveil-ssh-askpass", &["Password:"], 1),
        ("keyveil-git-askpass", &["get"], 1),
    ] {
        let out = run(name, args, b"");
        assert_eq!(out.status.code(), Some(code), "{name}");
        assert!(out.stdout.is_empty(), "{name} returned data");
    }
    let pin = run("keyveil-pinentry", &[], b"GETPIN\nBYE\n");
    assert!(pin.status.success());
    assert!(pin.stdout == b"OK ready\nERR 83886179 canceled\nOK\n");
    for op in ["upload", "receive"] {
        let remote = run(
            "git-remote-keyveil",
            &["origin", "https://example.invalid/repo.git"],
            format!("capabilities\nconnect git-{op}-pack\n").as_bytes(),
        );
        assert_eq!(remote.status.code(), Some(1));
        assert!(remote.stdout == b"connect\n\n");
    }

    // Stage the exports separately. Removing them restores the existing settings.
    for (kind, path) in [
        ("systemd", ".config/systemd/user/keyveild.service"),
        ("git-signing", ".gitconfig"),
    ] {
        let original = home.join(path);
        fs::create_dir_all(original.parent().unwrap()).unwrap();
        let backup = original.with_added_extension("saved");
        fs::write(&original, b"# previous\n").unwrap();
        let out = run("keyveil", &["export", kind], b"");
        assert!(out.status.success(), "{kind}");
        assert_eq!(fs::read(&original).unwrap(), b"# previous\n");
        let generated = home.join(format!("keyveil-{kind}.conf"));
        fs::write(&generated, &out.stdout).unwrap();
        fs::rename(&original, &backup).unwrap();
        symlink(&generated, &original).unwrap();
        assert_eq!(fs::read(&original).unwrap(), out.stdout);
        fs::rename(&backup, &original).unwrap();
        fs::remove_file(generated).unwrap();
        assert_eq!(fs::read(&original).unwrap(), b"# previous\n");
    }
}
