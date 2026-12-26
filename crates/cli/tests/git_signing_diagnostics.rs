use std::{
    fs,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
};

fn report(home: &Path) -> serde_json::Value {
    let output = Command::new(env!("CARGO_BIN_EXE_keyveil"))
        .env_clear()
        .env("HOME", home)
        .env("PATH", home)
        .env("GIT_CEILING_DIRECTORIES", home.parent().unwrap())
        .current_dir(home)
        .args(["integrations", "--json"])
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("private-marker"));
    assert!(!String::from_utf8_lossy(&output.stdout).contains(home.to_str().unwrap()));
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn ssh_signing_uses_the_effective_ssh_program_and_its_scope() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    symlink(
        env!("CARGO_BIN_EXE_keyveil"),
        root.join("keyveil-ssh-keygen"),
    )
    .unwrap();
    fs::write(
        root.join(".gitconfig"),
        "[gpg]\nformat = ssh\nprogram = private-marker\n[gpg \"ssh\"]\nprogram = keyveil-ssh-keygen\n",
    )
    .unwrap();
    let result = report(root);
    assert_eq!(result["git.signing"], "configured");
    assert_eq!(result["git.signing.scope"], "global");
    fs::write(
        root.join(".gitconfig"),
        format!(
            "[gpg]\nformat = ssh\n[gpg \"ssh\"]\nprogram = {}\n",
            root.join("keyveil-ssh-keygen").display()
        ),
    )
    .unwrap();
    let result = report(root);
    assert_eq!(result["git.signing"], "configured");
    assert_eq!(result["git.signing.scope"], "global");
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn ssh_signing_reports_missing_invalid_and_other_programs() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    symlink(env!("CARGO_BIN_EXE_keyveil"), root.join("other")).unwrap();
    fs::write(root.join("not-executable"), "private-marker").unwrap();
    fs::set_permissions(
        root.join("not-executable"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    for (program, expected, scope) in [
        (None, "unset", "unset"),
        (Some(""), "unset", "global"),
        (Some("private-marker"), "unavailable", "global"),
        (Some("not-executable"), "unavailable", "global"),
        (Some("./other"), "unavailable", "global"),
        (Some("other"), "other", "global"),
    ] {
        let setting = program.map_or(String::new(), |p| format!("[gpg \"ssh\"]\nprogram = {p}\n"));
        fs::write(
            root.join(".gitconfig"),
            format!("[gpg]\nformat = ssh\n{setting}"),
        )
        .unwrap();
        let result = report(root);
        assert_eq!(result["git.signing"], expected, "program: {program:?}");
        assert_eq!(result["git.signing.scope"], scope, "program: {program:?}");
    }
}

#[test]
fn ssh_program_scope_follows_local_overrides_instead_of_the_format_scope() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    symlink(
        env!("CARGO_BIN_EXE_keyveil"),
        root.join("keyveil-ssh-keygen"),
    )
    .unwrap();
    fs::write(
        root.join(".gitconfig"),
        "[gpg]\nformat = ssh\n[gpg \"ssh\"]\nprogram = keyveil-ssh-keygen\n",
    )
    .unwrap();
    let git = root.join(".git");
    for sub in ["objects", "refs"] {
        fs::create_dir_all(git.join(sub)).unwrap();
    }
    fs::write(git.join("HEAD"), "ref: refs/heads/main\n").unwrap();
    for (config, expected, scope) in [
        ("[gpg]\nformat = ssh\n", "configured", "global"),
        (
            "[gpg \"ssh\"]\nprogram = private-marker\n",
            "unavailable",
            "local",
        ),
        (
            "[gpg \"ssh\"]\nprogram = private-marker\nprogram = keyveil-ssh-keygen\n",
            "configured",
            "local",
        ),
    ] {
        fs::write(git.join("config"), config).unwrap();
        let result = report(root);
        assert_eq!(result["git.signing"], expected);
        assert_eq!(result["git.signing.scope"], scope);
    }
    fs::remove_file(git.join("config")).unwrap();
    let result = report(root);
    assert_eq!(result["git.signing"], "configured");
    assert_eq!(result["git.signing.scope"], "global");
}

#[test]
fn openpgp_defaults_aliases_and_other_formats_remain_independent_of_ssh_programs() {
    let home = tempfile::tempdir().unwrap();
    let root = home.path();
    symlink(env!("CARGO_BIN_EXE_keyveil"), root.join("keyveil-gpg")).unwrap();
    for (config, expected, scope) in [
        ("", "unset", "unset"),
        (
            "[gpg \"ssh\"]\nprogram = private-marker\n",
            "unset",
            "unset",
        ),
        ("[gpg]\nprogram = keyveil-gpg\n", "configured", "global"),
        (
            "[gpg \"openpgp\"]\nprogram = keyveil-gpg\n",
            "configured",
            "global",
        ),
        (
            "[gpg]\nformat = openpgp\nprogram = private-marker\n[gpg \"openpgp\"]\nprogram = keyveil-gpg\n[gpg \"ssh\"]\nprogram = private-marker\n",
            "configured",
            "global",
        ),
        (
            "[gpg \"openpgp\"]\nprogram = keyveil-gpg\n[gpg]\nprogram = private-marker\n",
            "unavailable",
            "global",
        ),
        (
            "[gpg]\nformat = x509\nprogram = keyveil-gpg\n[gpg \"ssh\"]\nprogram = private-marker\n",
            "other",
            "global",
        ),
    ] {
        fs::write(root.join(".gitconfig"), config).unwrap();
        let result = report(root);
        assert_eq!(result["git.signing"], expected);
        assert_eq!(result["git.signing.scope"], scope);
    }
}
