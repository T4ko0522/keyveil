//! Opt-in host runner. Guest results must be present even on a clean poweroff.
#[path = "../../microvm.rs"]
mod microvm;
#[path = "../src/bin/microvm/samples.rs"]
mod samples;

fn credentials_passed(serial: &str) -> bool {
    samples::clean(serial.as_bytes())
        && microvm::has_marker(serial, "KEYVEIL_INPUT_SUCCESS")
        && microvm::has_marker(serial, "KEYVEIL_LOGS_CLEAN")
}

#[test]
#[ignore = "requires Nix, KVM and the credential helpers in target/debug"]
fn secret_inputs_are_isolated_across_requests() {
    // Strip before Nix imports the executables. A full set of unstripped
    // development binaries can add several GiB to the host store.
    let inputs = microvm::stage(
        env!("CARGO_BIN_EXE_microvm"),
        &[
            "keyveil",
            "keyveild",
            "keyveil-pinentry",
            "keyveil-ssh-askpass",
            "keyveil-git-askpass",
            "keyveil-sudo-askpass",
            "keyveil-plugin-age",
            "keyveil-plugin-pkcs11",
            "keyveil-systemd-agent",
            "keyveil-polkit-agent",
        ],
    );
    let serial = microvm::run(
        "./poc/agent/vm/default.nix",
        &[
            "--argstr".as_ref(),
            "credentialDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    assert!(
        samples::clean(serial.as_bytes()),
        "input reached the console"
    );
    for line in serial.lines() {
        if let Some((_, event)) = line.rsplit_once(": ")
            && event.starts_with("KEYVEIL_INPUT ")
        {
            println!("{event}");
        }
    }
    assert!(credentials_passed(&serial), "missing input or log check");
}

#[test]
fn credentials_require_both_completion_and_clean_diagnostics() {
    let done = "KEYVEIL_INPUT_SUCCESS\nKEYVEIL_LOGS_CLEAN\n";
    assert!(credentials_passed(done));
    assert!(!credentials_passed("KEYVEIL_INPUT_SUCCESS\n"));
    assert!(!credentials_passed("KEYVEIL_LOGS_CLEAN\n"));
    assert!(!credentials_passed(&format!("{done}test: 917346\n")));
}

fn complete(serial: &str) -> bool {
    ["KEYVEIL_SSH_SUCCESS", "KEYVEIL_VM_LOCAL_SUCCESS"]
        .iter()
        .all(|expected| microvm::has_marker(serial, expected))
}

#[test]
#[ignore = "boots two NixOS generations in one disposable guest using KVM"]
fn nh_switch_in_disposable_guest() {
    nh_switch(false);
}

#[test]
#[ignore = "boots two NixOS generations with password-only sudo in a disposable guest"]
fn nh_password_switch_in_disposable_guest() {
    nh_switch(true);
}

fn nh_switch(test_password: bool) {
    let packaged = std::env::var("KEYVEIL_TEST_PACKAGED").as_deref() == Ok("1");
    let inputs = microvm::stage(env!("CARGO_BIN_EXE_microvm"), &[]);
    let serial = microvm::run(
        "./poc/agent/vm/nh.nix",
        &[
            "--arg".as_ref(),
            "packaged".as_ref(),
            if packaged { "true" } else { "false" }.as_ref(),
            "--arg".as_ref(),
            "testPassword".as_ref(),
            if test_password { "true" } else { "false" }.as_ref(),
            "--argstr".as_ref(),
            "probeDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    if test_password {
        assert!(
            samples::clean(serial.as_bytes()),
            "input reached the guest console"
        );
        assert!(microvm::has_marker(&serial, "NH_PASSWORD_CANCELLED"));
        assert!(microvm::has_marker(&serial, "NH_PASSWORD_SUCCESS"));
        assert!(microvm::has_marker(&serial, "AI_PASSWORD_LOGS_CLEAN"));
    }
    let failed = serial.lines().find_map(|line| {
        line.split_once("panicked at agent/src/bin/microvm/nh.rs:")?
            .1
            .split(':')
            .next()?
            .parse::<u32>()
            .ok()
    });
    for marker in [
        "NH_READY",
        "NH_REJECTED",
        "NH_SWITCHED",
        "NH_PROFILE_VERIFIED",
        "NH_HISTORY_VERIFIED",
    ] {
        assert!(
            microvm::has_marker(&serial, marker),
            "missing {marker}, guest line {failed:?}"
        );
        println!("{marker}");
    }
}

#[test]
#[ignore = "requires KVM and the presentation example for a stock SDDM login"]
fn user_wayland_niri() {
    user_wayland("niri", "P22_USER_MANAGER");
}

#[test]
#[ignore = "requires KVM and the presentation example for a stock SDDM login"]
fn user_wayland_sway() {
    user_wayland("sway", "P22_SESSION");
}

fn user_wayland(desktop: &str, placement: &str) {
    let inputs = microvm::stage(env!("CARGO_BIN_EXE_microvm"), &["examples/presentation"]);
    let serial = microvm::run(
        "./poc/agent/vm/wayland.nix",
        &[
            "--argstr".as_ref(),
            "desktop".as_ref(),
            desktop.as_ref(),
            "--argstr".as_ref(),
            "probeDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    let failure = serial.lines().find_map(|line| {
        let (file, location) = line
            .split_once("panicked at agent/src/bin/microvm/")?
            .1
            .split_once(':')?;
        Some((file, location.split(':').next()?.parse::<u32>().ok()?))
    });
    for marker in [
        "P22_LOGIN",
        "P22_NO_CANDIDATE",
        "P22_OTHER_REJECTED",
        "P22_MULTIPLE_CANDIDATES",
        "P22_AMBIGUOUS",
        "P22_STALE_SOCKET",
        "P22_INCOMPLETE",
        "P22_UNPRIVILEGED_PEER",
        "P22_WRONG_PLACEMENT",
        placement,
        "P22_PRESENTED",
        "P22_LOCKED",
        "P22_SHORT_LOCK",
        "P22_BUS_CLOSED",
        "P22_LOGOUT",
        "P22_RELOGIN",
        "P22_DONE",
    ] {
        assert!(
            microvm::has_marker(&serial, marker),
            "{desktop}: missing {marker}, guest line {failure:?}"
        );
        println!("{marker}");
    }
}

#[test]
#[ignore = "boots the Keyveil NixOS module and SDDM with niri-session using KVM"]
fn user_display_niri_in_disposable_guest() {
    user_display("niri", "USER_DISPLAY_USER_MANAGER");
}

#[test]
#[ignore = "boots the Keyveil NixOS module and SDDM with Sway using KVM"]
fn user_display_sway_in_disposable_guest() {
    user_display("sway", "USER_DISPLAY_SESSION");
}

#[test]
#[ignore = "boots SDDM with an explicit Labwc profile and no compositor preset using KVM"]
fn user_display_labwc_in_disposable_guest() {
    user_display("labwc", "USER_DISPLAY_SESSION");
}

fn user_display(desktop: &str, placement: &str) {
    let inputs = microvm::stage(
        env!("CARGO_BIN_EXE_microvm"),
        &[
            "keyveil-display-connect",
            "keyveil",
            "keyveild",
            "keyveil-ai-askpass",
            "keyveil-sudo-source",
            "examples/presentation",
        ],
    );
    let serial = microvm::run(
        "./poc/agent/vm/user-display.nix",
        &[
            "--argstr".as_ref(),
            "desktop".as_ref(),
            desktop.as_ref(),
            "--argstr".as_ref(),
            "probeDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    let failed = serial.lines().find_map(|line| {
        let (file, location) = line
            .split_once("panicked at agent/src/bin/microvm/")?
            .1
            .split_once(':')?;
        if !matches!(file, "user_display.rs" | "wayland.rs" | "session.rs") {
            return None;
        }
        Some((file, location.split(':').next()?.parse::<u32>().ok()?))
    });
    for marker in [
        "USER_DISPLAY_NO_OBSERVER",
        "USER_DISPLAY_READY",
        "USER_DISPLAY_PREFLIGHT",
        placement,
        "USER_DISPLAY_WRONG_PEER",
        "USER_DISPLAY_AMBIGUOUS",
        "USER_DISPLAY_INCOMPLETE",
        "USER_DISPLAY_NO_IPC",
        "USER_DISPLAY_AI_SUDO",
        "USER_DISPLAY_WRONG_PLACEMENT",
        "USER_DISPLAY_DIALOG",
        "USER_DISPLAY_PRESENTED",
        "USER_DISPLAY_REVOKED",
        "USER_DISPLAY_RECONNECTED",
        "USER_DISPLAY_SHORT_LOCK",
        "USER_DISPLAY_LOGOUT",
        "USER_DISPLAY_RELOGIN",
        "USER_DISPLAY_DONE",
    ] {
        assert!(
            microvm::has_marker(&serial, marker),
            "{desktop}: missing {marker}, guest line {failed:?}"
        );
        println!("{marker}");
    }
}

#[test]
#[ignore = "requires KVM and the Rune presentation example in target/debug/examples"]
fn dedicated_display_in_disposable_guest() {
    let inputs = microvm::stage(env!("CARGO_BIN_EXE_microvm"), &["examples/presentation"]);
    let serial = microvm::run(
        "./poc/agent/vm/display.nix",
        &[
            "--argstr".as_ref(),
            "probeDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    for marker in [
        "P18_DRIVER",
        "P18_SERVICE",
        "P18_WRONG_PEER",
        "P18_CONNECTED",
        "P18_PRESENTED",
        "P18_REVOKED",
        "P18_DONE",
    ] {
        assert!(microvm::has_marker(&serial, marker), "missing {marker}");
        println!("{marker}");
    }
}

#[test]
#[ignore = "builds and boots the isolated x86_64-linux microvm.nix guest using KVM"]
fn cli_mcp_and_ssh_in_disposable_guest() {
    let serial = microvm::run("./poc/agent/vm/default.nix", &[]);
    for line in serial.lines() {
        if let Some((_, event)) = line.rsplit_once(": ")
            && event.starts_with("KEYVEIL_")
        {
            println!("{event}");
        }
    }
    assert!(complete(&serial), "missing guest completion marker");
}

#[test]
#[ignore = "builds and boots the isolated sudo microvm.nix guest using KVM"]
fn sudo_requests_in_disposable_guest() {
    let inputs = microvm::stage(
        env!("CARGO_BIN_EXE_microvm"),
        &[
            "keyveil",
            "keyveild",
            "keyveil-polkit-agent",
            "keyveil-ai-askpass",
            "keyveil-sudo-source",
        ],
    );
    let serial = microvm::run(
        "./poc/agent/vm/default.nix",
        &[
            "--arg".as_ref(),
            "testSudoOnly".as_ref(),
            "true".as_ref(),
            "--argstr".as_ref(),
            "credentialDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    for line in serial.lines() {
        if let Some((_, event)) = line.rsplit_once(": ")
            && event.starts_with("KEYVEIL_")
        {
            println!("{event}");
        }
    }
    assert!(
        microvm::has_marker(&serial, "KEYVEIL_VM_LOCAL_SUCCESS"),
        "missing sudo completion marker"
    );
    for marker in [
        "KEYVEIL_VM_HELD_WITHDRAWN",
        "KEYVEIL_VM_DISPLAY_REJECTED",
        "KEYVEIL_VM_LOCK_REVOKED",
    ] {
        assert!(microvm::has_marker(&serial, marker), "missing {marker}");
    }
    assert!(
        microvm::has_marker(&serial, "KEYVEIL_VM_SELECTION_SUCCESS"),
        "missing real sudo selection check"
    );
}

#[test]
#[ignore = "boots an isolated guest with password-only sudo and the AI Sudo display"]
fn ai_sudo_password_in_disposable_guest() {
    let inputs = microvm::stage(
        env!("CARGO_BIN_EXE_microvm"),
        &[
            "keyveil",
            "keyveild",
            "keyveil-polkit-agent",
            "keyveil-ai-askpass",
            "keyveil-sudo-source",
        ],
    );
    let serial = microvm::run(
        "./poc/agent/vm/default.nix",
        &[
            "--arg".as_ref(),
            "testSudoOnly".as_ref(),
            "true".as_ref(),
            "--arg".as_ref(),
            "testPassword".as_ref(),
            "true".as_ref(),
            "--argstr".as_ref(),
            "credentialDir".as_ref(),
            inputs.path().as_os_str(),
        ],
    );
    assert!(
        samples::clean(serial.as_bytes()),
        "input reached the guest console"
    );
    let failed = serial.lines().find_map(|line| {
        line.split_once("panicked at agent/src/bin/microvm/password.rs:")?
            .1
            .split(':')
            .next()?
            .parse::<u32>()
            .ok()
    });
    for marker in [
        "AI_PASSWORD_SUCCESS",
        "AI_YUBIKEY_PASSWORD_REJECTED",
        "AI_PASSWORD_RETRIED",
        "AI_PASSWORD_CANCELLED",
        "AI_EITHER_PASSWORD_SUCCESS",
        "AI_BOTH_PASSWORD_SUCCESS",
        "AI_PASSWORD_LOGS_CLEAN",
        "KEYVEIL_VM_LOCAL_SUCCESS",
    ] {
        assert!(
            microvm::has_marker(&serial, marker),
            "missing {marker}, guest line {failed:?}"
        );
        println!("{marker}");
    }
}

#[test]
fn clean_poweroff_or_a_partial_run_is_not_a_pass() {
    assert!(!complete("systemd: Powering off"));
    assert!(!complete("KEYVEIL_VM_LOCAL_SUCCESS\n"));
    assert!(!complete("KEYVEIL_SSH_SUCCESS\n"));
    assert!(!complete(
        "KEYVEIL_SSH_SUCCESS\nKEYVEIL_VM_LOCAL_SUCCESS extra"
    ));
    assert!(complete(
        "[ 12.1] probe[12]: KEYVEIL_SSH_SUCCESS\r\n[ 33.7] probe[33]: KEYVEIL_VM_LOCAL_SUCCESS\r\n"
    ));
}
