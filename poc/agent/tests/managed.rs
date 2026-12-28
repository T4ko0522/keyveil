//! Managed credentials are tested only in a disposable, offline guest.
#[path = "../../microvm.rs"]
mod microvm;
#[path = "../src/bin/microvm/samples.rs"]
mod samples;

fn verify(serial: &str, events: &[&str]) {
    assert!(
        samples::clean(serial.as_bytes()),
        "test input reached console"
    );
    let failure = serial.lines().find_map(|line| {
        let site = line.split_once("panicked at agent/src/bin/managed")?.1;
        let (module, location) = site.split_once(".rs:")?;
        let line = location.split(':').next()?.parse::<u32>().ok()?;
        module
            .chars()
            .all(|c| c.is_ascii_lowercase() || "/_".contains(c))
            .then_some((module, line))
    });
    for event in events {
        assert!(
            microvm::has_marker(serial, event),
            "missing {event}, guest site {failure:?}"
        );
        println!("{event}");
    }
}

#[test]
#[ignore = "requires KVM and NixOS"]
fn managed_gpg_origin_in_disposable_guest() {
    let inputs = microvm::stage(env!("CARGO_BIN_EXE_managed"), &[]);
    let serial = microvm::run(
        "./poc/agent/vm/origin.nix",
        &[
            "--argstr".as_ref(),
            "probeDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    verify(
        &serial,
        &[
            "AGENT_PRIVATE",
            "AGENT_BOUND",
            "AGENT_SIGNED",
            "AGENT_CACHED",
            "AGENT_DECRYPTED",
        ],
    );
}

#[test]
#[ignore = "requires KVM, NixOS and the scoped debug binaries"]
fn managed_pinentry_in_disposable_guest() {
    suite(
        "openpgp",
        &["keyveil-gpg", "keyveil-pinentry"],
        &[
            "GPG_SEEDED",
            "AGENT_PRIVATE",
            "GPG_CANCEL",
            "GPG_DISCONNECT",
            "GPG_LOCK",
            "GPG_SIGN",
            "GPG_CACHE",
            "GPG_GIT",
            "GPG_TOUCH",
            "GPG_DECRYPT",
        ],
    );
}

fn suite(name: &str, programs: &[&str], markers: &[&str]) {
    let mut names = vec!["keyveil", "keyveild", "keyveil-credential-broker"];
    names.extend_from_slice(programs);
    let inputs = microvm::stage(env!("CARGO_BIN_EXE_managed"), &names);
    let serial = microvm::run(
        "./poc/agent/vm/managed.nix",
        &[
            "--argstr".as_ref(),
            "probeDir".as_ref(),
            inputs.path().as_os_str(),
            "--argstr".as_ref(),
            "suite".as_ref(),
            name.as_ref(),
        ],
    );
    verify(&serial, markers);
    verify(&serial, &["MANAGED_OK"]);
}

#[test]
#[ignore = "requires KVM, NixOS and scoped debug binaries"]
fn managed_sudo_in_disposable_guest() {
    suite(
        "sudo",
        &["keyveil-sudo-askpass", "keyveil-sudo-source"],
        &[
            "SUDO_SOURCE_PRIVATE",
            "SUDO_CANCEL",
            "SUDO_LOCK",
            "SUDO_PAM",
            "SUDO_CACHE",
            "SUDO_REVOKED",
        ],
    );
}

#[test]
#[ignore = "requires KVM, NixOS and scoped debug binaries"]
fn managed_ssh_in_disposable_guest() {
    suite(
        "ssh",
        &[
            "keyveil-ssh",
            "keyveil-ssh-add",
            "keyveil-ssh-askpass",
            "keyveil-ssh-keygen",
        ],
        &[
            "SSH_SEEDED",
            "SSH_PRIVATE",
            "SSH_CANCEL",
            "SSH_LOGIN",
            "SSH_PUBLIC",
            "SSH_WITHDRAWN",
            "SSH_AGENT",
            "SSH_SIGN_CACHED",
            "SSH_SIGN",
        ],
    );
}

#[test]
#[ignore = "requires KVM, NixOS and scoped debug binaries"]
fn managed_git_in_disposable_guest() {
    suite(
        "git",
        &[
            "git-remote-keyveil",
            "keyveil-git-publish",
            "keyveil-git-askpass",
        ],
        &[
            "GIT_SEEDED",
            "GIT_TARGET",
            "GIT_CANCEL",
            "GIT_CLONED",
            "GIT_REJECTED",
            "GIT_LOCK",
            "GIT_DISCONNECT",
            "GIT_WITHDRAWN",
            "GIT_PUSHED",
            "GIT_FETCHED",
        ],
    );
}
