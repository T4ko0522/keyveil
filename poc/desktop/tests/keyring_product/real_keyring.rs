use super::*;
use zbus::{
    blocking::Connection,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

fn answer(root: &Path, marker: &'static str) -> thread::JoinHandle<()> {
    let root = root.to_owned();
    thread::spawn(move || {
        assert!(wait_state(&root, "active", Duration::from_secs(15)));
        thread::sleep(Duration::from_millis(600));
        println!("\n{marker}");
        std::io::stdout().flush().unwrap();
    })
}
fn finish(connection: &Connection, path: &str) -> (bool, OwnedValue) {
    assert_ne!(path, "/");
    let prompt = zbus::blocking::Proxy::new(
        connection,
        "org.freedesktop.secrets",
        path,
        "org.freedesktop.Secret.Prompt",
    )
    .unwrap();
    let mut completed = prompt.receive_signal("Completed").unwrap();
    prompt.call::<_, _, ()>("Prompt", &("",)).unwrap();
    completed.next().unwrap().body().deserialize().unwrap()
}
pub(super) fn exercise(connection: &Connection, root: &Path) {
    let daemon = std::env::var_os("KEYVEIL_KEYRING_DAEMON")
        .expect("set KEYVEIL_KEYRING_DAEMON to the test-enabled daemon");
    assert!(Path::new(&daemon).is_absolute());
    let data = tempfile::tempdir().unwrap();
    let mut child = Process(
        Command::new(daemon)
            .args(["--foreground", "--components=secrets"])
            .arg(format!(
                "--control-directory={}",
                data.path().join("control").display()
            ))
            .env("HOME", data.path())
            .env("XDG_DATA_HOME", data.path().join("data"))
            .env(
                "GNOME_KEYRING_TEST_PROMPTER",
                "org.gnome.keyring.SystemPrompter",
            )
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let dbus = zbus::blocking::fdo::DBusProxy::new(connection).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !dbus
        .name_has_owner("org.freedesktop.secrets".try_into().unwrap())
        .unwrap()
    {
        assert!(child.0.try_wait().unwrap().is_none());
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    let service = zbus::blocking::Proxy::new(
        connection,
        "org.freedesktop.secrets",
        "/org/freedesktop/secrets",
        "org.freedesktop.Secret.Service",
    )
    .unwrap();
    let properties = std::collections::HashMap::from([(
        "org.freedesktop.Secret.Collection.Label",
        Value::from("Keyveil disposable product fixture"),
    )]);
    let (_, prompt): (OwnedObjectPath, OwnedObjectPath) =
        service.call("CreateCollection", &(properties, "")).unwrap();
    let driver = answer(root, "FIXTURE repeat");
    let (dismissed, result) = finish(connection, prompt.as_str());
    driver.join().unwrap();
    assert!(!dismissed);
    let collection = OwnedObjectPath::try_from(result).unwrap();
    let collection_proxy: zbus::blocking::Proxy = zbus::blocking::proxy::Builder::new(connection)
        .destination("org.freedesktop.secrets")
        .unwrap()
        .path(collection.as_str())
        .unwrap()
        .interface("org.freedesktop.Secret.Collection")
        .unwrap()
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()
        .unwrap();
    assert!(!collection_proxy.get_property::<bool>("Locked").unwrap());
    println!("\nKEYVEIL_REAL_PRODUCT_COMPLETED:create");
    let (locked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
        service.call("Lock", &(vec![collection.clone()],)).unwrap();
    assert_eq!(locked, vec![collection.clone()]);
    assert_eq!(prompt.as_str(), "/");
    assert!(collection_proxy.get_property::<bool>("Locked").unwrap());
    for (marker, cancel) in [("FIXTURE keyring-partial", true), ("FIXTURE masked", false)] {
        assert!(wait_state(root, "idle", Duration::from_secs(10)));
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) = service
            .call("Unlock", &(vec![collection.clone()],))
            .unwrap();
        let driver = answer(root, marker);
        let (dismissed, result) = finish(connection, prompt.as_str());
        driver.join().unwrap();
        assert_eq!(dismissed, cancel);
        assert_eq!(
            collection_proxy.get_property::<bool>("Locked").unwrap(),
            cancel
        );
        if !cancel {
            assert_eq!(
                Vec::<OwnedObjectPath>::try_from(result).unwrap(),
                vec![collection.clone()]
            );
        }
        println!(
            "\nKEYVEIL_REAL_PRODUCT_COMPLETED:{}",
            if cancel { "cancel" } else { "unlock" }
        );
    }
    assert!(
        std::fs::read_dir(data.path().join("data/keyrings"))
            .unwrap()
            .next()
            .is_some()
    );
}
