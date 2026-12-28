use super::*;

pub(super) fn system_display() -> (PathBuf, PathBuf) {
    // keyveild requires a private XDG_RUNTIME_DIR. Only grant traversal of
    // the compositor's own directory and access to its Wayland socket.
    let runtime = Path::new("/run/keyveil-compositor");
    let socket = |prefix: &str| {
        fs::read_dir(runtime)
            .unwrap()
            .flatten()
            .find(|entry| {
                entry.file_name().to_string_lossy().starts_with(prefix)
                    && entry.file_type().is_ok_and(|kind| kind.is_socket())
            })
            .map(|entry| entry.path())
    };
    let mut display = None;
    let mut ipc = None;
    wait_for("system compositor", || {
        display = socket("wayland-");
        ipc = socket("sway-ipc.");
        display.is_some() && ipc.is_some()
    });
    let display = display.unwrap();
    allow(runtime, "--x");
    allow(&display, "rw-");
    std::os::unix::fs::symlink(&display, runtime.join("selected")).unwrap();
    (display, ipc.unwrap())
}

pub(crate) fn allow(path: &Path, mode: &str) {
    let accounts = fs::read_to_string("/etc/passwd").unwrap();
    for role in [
        "keyveil-sudo",
        "keyveil-gpg",
        "keyveil-git",
        "keyveil-sudo-input",
        "keyveil-ssh",
    ] {
        if !accounts
            .lines()
            .any(|row| row.split_once(':').is_some_and(|(name, _)| name == role))
        {
            continue;
        }
        assert!(
            Command::new(format!("{SW}/setfacl"))
                .args(["-m", &format!("u:{role}:{mode}")])
                .arg(path)
                .status()
                .unwrap()
                .success()
        );
    }
}
