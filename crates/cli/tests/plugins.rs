use std::{fs, os::unix::fs::symlink, process::Command};
#[test]
fn bundle_applies_only_configured_commands() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let exe = root.join("bin/keyveil");
    fs::create_dir(root.join("bin")).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_keyveil"), &exe).unwrap();
    let run = |op: &str| {
        Command::new(&exe)
            .args(["plugins", op])
            .env_clear()
            .env("HOME", root)
            .output()
            .unwrap()
    };
    let bin = root.join(".local/share/keyveil/current/bin");
    let config = root.join(".config/keyveil/config.toml");
    fs::create_dir_all(config.parent().unwrap()).unwrap();
    let ssh = root.join("libexec/keyveil/plugins/ssh/bin/ssh");
    fs::create_dir_all(ssh.parent().unwrap()).unwrap();
    symlink("/bin/sh", &ssh).unwrap();
    assert!(run("list").status.success());
    assert!(!bin.exists());
    fs::write(&config, "[plugins.ssh]\nenable=true").unwrap();
    assert!(run("apply").status.success());
    assert_eq!(fs::read_link(bin.join("ssh")).unwrap(), ssh);
    assert!(run("apply").status.success());
    assert!(
        String::from_utf8(run("list").stdout)
            .unwrap()
            .contains("ssh\tyes\tactive")
    );
    fs::write(&config, "[plugins.nh]\nenable=true").unwrap();
    assert!(!run("apply").status.success());
    assert!(bin.join("ssh").exists());
    fs::write(&config, "[plugins.unknown]\nenable=true").unwrap();
    assert!(!run("apply").status.success());
    assert!(bin.join("ssh").exists());
    let nh = root.join("libexec/keyveil/plugins/nh/bin/nh");
    fs::create_dir_all(nh.parent().unwrap()).unwrap();
    symlink("/bin/sh", &nh).unwrap();
    fs::write(&config, "[plugins]\nnh.enable=true\nssh.enable=false").unwrap();
    assert!(run("apply").status.success());
    assert_eq!(fs::read_link(bin.join("nh")).unwrap(), nh);
    assert!(!bin.join("ssh").is_symlink());
    fs::write(&config, "").unwrap();
    assert!(run("apply").status.success());
    assert!(!bin.join("ssh").is_symlink());
    assert!(!bin.join("nh").is_symlink());
    fs::write(bin.join("ssh"), "unmanaged").unwrap();
    fs::write(&config, "[plugins.ssh]\nenable=true").unwrap();
    assert!(!run("apply").status.success());
    assert_eq!(fs::read_to_string(bin.join("ssh")).unwrap(), "unmanaged");
}

#[test]
fn appimage_links_survive_unmount_and_require_complete_plugins() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let mount = root.join("mounted/usr");
    let exe = mount.join("bin/keyveil");
    fs::create_dir_all(exe.parent().unwrap()).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_keyveil"), &exe).unwrap();
    let image = root.join("Keyveil.AppImage");
    fs::copy("/bin/sh", &image).unwrap();
    let apply = || {
        Command::new(&exe)
            .args(["plugins", "apply"])
            .env_clear()
            .env("HOME", root)
            .env("KEYVEIL_APPIMAGE", &image)
            .env("XDG_DATA_HOME", root.join("data"))
            .output()
            .unwrap()
            .status
            .success()
    };
    let cfg = root.join(".config/keyveil/config.toml");
    fs::create_dir_all(cfg.parent().unwrap()).unwrap();
    fs::write(
        &cfg,
        "[plugins]\nssh.enable=true\nage.enable=true\npkcs11.enable=true",
    )
    .unwrap();
    let bin = root.join("data/keyveil/current/bin");
    let tools = [
        ("age", "age-plugin-yubikey"),
        ("ssh", "ssh"),
        ("pkcs11", "pkcs11-tool"),
        ("pkcs11", "yubico-piv-tool"),
    ];
    for (plugin, name) in tools {
        let base = mount
            .join("libexec/keyveil/plugins")
            .join(plugin)
            .join("bin");
        fs::create_dir_all(&base).unwrap();
        if name == "yubico-piv-tool" {
            assert!(!apply());
            assert!(!bin.exists());
        }
        symlink("/bin/sh", base.join(name)).unwrap();
    }
    assert!(apply());
    fs::remove_dir_all(mount).unwrap();
    for (_, name) in tools {
        assert_eq!(
            bin.join(name).canonicalize().unwrap(),
            image.canonicalize().unwrap()
        );
    }
}
