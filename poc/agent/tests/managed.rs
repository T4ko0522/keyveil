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
    let inputs = microvm::stage(
        env!("CARGO_BIN_EXE_managed"),
        &[
            "keyveil",
            "keyveild",
            "keyveil-gpg",
            "keyveil-pinentry",
            "keyveil-credential-broker",
        ],
    );
    let serial = microvm::run(
        "./poc/agent/vm/managed.nix",
        &[
            "--argstr".as_ref(),
            "probeDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    verify(
        &serial,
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
            "MANAGED_OK",
        ],
    );
}
