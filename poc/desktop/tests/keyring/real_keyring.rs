use super::*;
use futures_lite::StreamExt;

#[test]
#[ignore = "requires bwrap, KEYVEIL_KEYRING_DAEMON and KEYVEIL_GCR_LIBRARY"]
fn real_keyring_create_lock_unlock_cancel_in_sandbox() {
    run_keyring(false);
}

#[test]
#[ignore = "requires bwrap, KEYVEIL_KEYRING_DAEMON and KEYVEIL_GCR_LIBRARY"]
fn independent_prompter_creates_locks_and_unlocks_real_keyring() {
    run_keyring(true);
}

fn run_keyring(independent: bool) {
    let library = std::env::var("KEYVEIL_GCR_LIBRARY").unwrap();
    let daemon = std::env::var("KEYVEIL_KEYRING_DAEMON").unwrap();
    let executable = std::env::current_exe().unwrap();
    let parent_mount = std::fs::read_link("/proc/self/ns/mnt").unwrap();
    let parent_net = std::fs::read_link("/proc/self/ns/net").unwrap();
    let dbus = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|p| p.join("dbus-daemon"))
        .find(|p| p.is_file())
        .unwrap()
        .canonicalize()
        .unwrap();
    let config = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../crates/daemon/tests/private-session.conf"
    );
    let mut command = Command::new("bwrap");
    command
        .args([
            "--unshare-all",
            "--die-with-parent",
            "--new-session",
            "--ro-bind",
            "/nix/store",
            "/nix/store",
            "--proc",
            "/proc",
            "--dev",
            "/dev",
            "--tmpfs",
            "/tmp",
            "--clearenv",
            "--ro-bind",
        ])
        .arg(executable)
        .arg("/fixture")
        .args([
            "--ro-bind",
            config,
            config,
            "--setenv",
            "HOME",
            "/tmp/home",
            "--setenv",
            "XDG_DATA_HOME",
            "/tmp/home/data",
            "--setenv",
            "XDG_RUNTIME_DIR",
            "/tmp/runtime",
            "--setenv",
            "PATH",
        ])
        .arg("/")
        .arg("--ro-bind")
        .arg(dbus)
        .arg("/dbus-daemon")
        .args([
            "--setenv",
            "KEYVEIL_PARENT_MOUNT",
            parent_mount.to_str().unwrap(),
            "--setenv",
            "KEYVEIL_PARENT_NET",
            parent_net.to_str().unwrap(),
            "--setenv",
            "KEYVEIL_GCR_LIBRARY",
            &library,
            "--setenv",
            "KEYVEIL_KEYRING_DAEMON",
            &daemon,
            "--setenv",
            "KEYVEIL_KEYRING_CHILD",
            "1",
            "--setenv",
            "KEYVEIL_GCR_INDEPENDENT",
            if independent { "1" } else { "0" },
            "--",
            "/fixture",
            "--exact",
            "real_gcr::real_keyring::keyring_child",
            "--ignored",
            "--nocapture",
        ]);
    run_one_child(&mut command, 30, "keyring");
}

#[test]
#[ignore = "sandbox child only"]
fn keyring_child() {
    if std::env::var("KEYVEIL_KEYRING_CHILD").as_deref() != Ok("1") {
        return;
    }
    for (kind, variable) in [
        ("mnt", "KEYVEIL_PARENT_MOUNT"),
        ("net", "KEYVEIL_PARENT_NET"),
    ] {
        assert_ne!(
            std::fs::read_link(format!("/proc/self/ns/{kind}"))
                .unwrap()
                .to_str()
                .unwrap(),
            std::env::var(variable).unwrap()
        );
    }
    assert!(!std::path::Path::new("/etc/passwd").exists());
    for dir in ["/tmp/home/data", "/tmp/runtime"] {
        std::fs::create_dir_all(dir).unwrap();
    }
    use std::os::unix::fs::MetadataExt;
    let uid = std::fs::metadata("/proc/self").unwrap().uid();
    std::fs::create_dir_all("/etc").unwrap();
    std::fs::write(
        "/etc/passwd",
        format!("fixture:x:{uid}:{uid}:Fixture:/tmp/home:/bin/false\n"),
    )
    .unwrap();
    std::fs::write("/etc/group", format!("fixture:x:{uid}:\n")).unwrap();
    let bus = PrivateBus::start();
    // Set the private address before starting GIO worker threads.
    unsafe {
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", bus.address.trim());
    }
    let lib = Library::open();
    let start = api!(
        lib,
        "gcr_mock_prompter_start",
        unsafe extern "C" fn() -> *const c_char
    );
    let stop = api!(lib, "gcr_mock_prompter_stop", unsafe extern "C" fn());
    let expect = api!(
        lib,
        "gcr_mock_prompter_expect_password_ok",
        unsafe extern "C" fn(*const c_char, *const c_char, ...)
    );
    let cancel = api!(
        lib,
        "gcr_mock_prompter_expect_password_cancel",
        unsafe extern "C" fn()
    );
    let expecting = api!(
        lib,
        "gcr_mock_prompter_is_expecting",
        unsafe extern "C" fn() -> c_int
    );
    let name = unsafe { CStr::from_ptr(start()).to_str().unwrap().to_owned() };
    let independent = (std::env::var("KEYVEIL_GCR_INDEPENDENT").as_deref() == Ok("1"))
        .then(|| super::independent::Prompter::start(&lib));
    let name = independent
        .as_ref()
        .map_or(name.as_str(), |prompter| prompter.destination.as_str());
    let daemon = Command::new(std::env::var("KEYVEIL_KEYRING_DAEMON").unwrap())
        .args([
            "--foreground",
            "--components=secrets",
            "--control-directory=/tmp/runtime/control",
        ])
        .env("GNOME_KEYRING_TEST_PROMPTER", name)
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    struct Daemon(Child);
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _daemon = Daemon(daemon);
    let connection = bus.connect();
    let dbus = zbus::block_on(DBusProxy::new(&connection)).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while !zbus::block_on(dbus.name_has_owner("org.freedesktop.secrets".try_into().unwrap()))
        .unwrap()
    {
        assert!(
            std::time::Instant::now() < deadline,
            "secret service did not start"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let service = zbus::block_on(zbus::Proxy::new(
        &connection,
        "org.freedesktop.secrets",
        "/org/freedesktop/secrets",
        "org.freedesktop.Secret.Service",
    ))
    .unwrap();
    unsafe {
        expect(
            c"public-keyring-fixture".as_ptr(),
            c"password-new".as_ptr(),
            1 as c_int,
            null::<c_char>(),
        );
    }
    let properties = std::collections::HashMap::from([(
        "org.freedesktop.Secret.Collection.Label",
        zbus::Variant::from("Keyveil isolated fixture"),
    )]);
    let (_, prompt): (zbus::OwnedObjectPath, zbus::OwnedObjectPath) =
        zbus::block_on(service.call("CreateCollection", &(properties, ""))).unwrap();
    let (dismissed, result) = finish_secret_prompt(&connection, prompt.as_str());
    assert!(!dismissed);
    let collection = zbus::OwnedObjectPath::try_from(result).unwrap();
    let collection_proxy: zbus::Proxy = zbus::block_on(
        zbus::proxy::Builder::new(&connection)
            .destination("org.freedesktop.secrets")
            .path(collection.as_str())
            .interface("org.freedesktop.Secret.Collection")
            .cache_properties(zbus::proxy::CacheProperties::No)
            .build(),
    )
    .unwrap();
    assert!(!zbus::block_on(collection_proxy.get_property::<bool>("Locked")).unwrap());
    let (locked, lock_prompt): (Vec<zbus::OwnedObjectPath>, zbus::OwnedObjectPath) =
        zbus::block_on(service.call("Lock", &(vec![collection.clone()],))).unwrap();
    assert_eq!(locked, vec![collection.clone()]);
    assert_eq!(lock_prompt.as_str(), "/");
    assert!(zbus::block_on(collection_proxy.get_property::<bool>("Locked")).unwrap());
    unsafe {
        cancel();
    }
    let (_, prompt): (Vec<zbus::OwnedObjectPath>, zbus::OwnedObjectPath) =
        zbus::block_on(service.call("Unlock", &(vec![collection.clone()],))).unwrap();
    assert!(finish_secret_prompt(&connection, prompt.as_str()).0);
    assert!(zbus::block_on(collection_proxy.get_property::<bool>("Locked")).unwrap());
    unsafe {
        expect(
            c"public-keyring-fixture".as_ptr(),
            c"password-new".as_ptr(),
            0 as c_int,
            null::<c_char>(),
        );
    }
    let (_, prompt): (Vec<zbus::OwnedObjectPath>, zbus::OwnedObjectPath) =
        zbus::block_on(service.call("Unlock", &(vec![collection.clone()],))).unwrap();
    let (dismissed, unlocked) = finish_secret_prompt(&connection, prompt.as_str());
    assert!(!dismissed);
    assert_eq!(
        Vec::<zbus::OwnedObjectPath>::try_from(unlocked).unwrap(),
        vec![collection.clone()]
    );
    assert!(!zbus::block_on(collection_proxy.get_property::<bool>("Locked")).unwrap());
    assert_eq!(unsafe { expecting() }, 0);
    assert!(
        std::fs::read_dir("/tmp/home/data/keyrings")
            .unwrap()
            .next()
            .is_some()
    );
    drop(_daemon);
    drop(independent);
    unsafe {
        stop();
    }
    println!("\nKEYVEIL_CHILD_COMPLETED:keyring");
}

fn finish_secret_prompt(connection: &Connection, path: &str) -> (bool, zbus::OwnedVariant) {
    assert_ne!(path, "/");
    let prompt = zbus::block_on(zbus::Proxy::new(
        connection,
        "org.freedesktop.secrets",
        path,
        "org.freedesktop.Secret.Prompt",
    ))
    .unwrap();
    let mut completed = zbus::block_on(prompt.receive_signal("Completed")).unwrap();
    zbus::block_on(prompt.call::<_, _, ()>("Prompt", &("",))).unwrap();
    zbus::block_on(completed.next())
        .unwrap()
        .body()
        .deserialize()
        .unwrap()
}
