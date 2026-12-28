#[test]
fn installs_default_package() {
    assert_eq!(env!("PACKAGE"), "true");
}

#[cfg(home_manager)]
#[test]
fn home_manager_activates_the_packaged_user_service() {
    assert_eq!(env!("ASSERTIONS"), "true");
    assert_eq!(env!("UNIT"), "true");
    assert_eq!(env!("AUTOSTART"), "true");
}

#[cfg(nixos)]
#[test]
fn nixos_leaves_startup_to_the_user() {
    assert_eq!(env!("SYSTEM_SERVICE"), "false");
    assert_eq!(env!("USER_SERVICE"), "false");
}

#[cfg(nixos)]
#[test]
fn ai_sudo_exposes_only_the_selected_users_listener() {
    assert_eq!(env!("AI_SUDO"), "true");
}

#[cfg(nixos)]
#[test]
fn protected_gpg_separates_the_public_listener_from_the_private_agent() {
    assert_eq!(env!("GPG"), "true");
}

#[cfg(nixos)]
#[test]
fn sudo_display_has_no_capabilities_and_the_reader_check_is_private() {
    assert_eq!(env!("SUDO_INPUT"), "true");
}

#[cfg(nixos)]
#[test]
fn protected_ssh_keeps_agent_and_key_selection_in_the_service() {
    assert_eq!(env!("SSH"), "true");
}

#[cfg(nixos)]
#[test]
fn git_transport_uses_a_private_service_and_registered_repositories() {
    assert_eq!(env!("GIT"), "true");
}
