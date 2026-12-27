use std::{
    collections::HashMap,
    fs,
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
use zbus::{OwnedVariant, Proxy, connection::Builder};
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
#[ignore = "requires KEYVEIL_POLKITD and unprivileged mount namespaces"]
fn real_authority_registration_and_competition() {
    if std::env::var_os("KEYVEIL_AUTHORITY_PRIVATE").is_none() {
        assert!(
            Command::new("unshare")
                .args(["--user", "--map-root-user", "--mount", "--fork"])
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--ignored",
                    "--exact",
                    "real_authority_registration_and_competition",
                    "--nocapture"
                ])
                .env(
                    "KEYVEIL_AUTHORITY_PRIVATE",
                    fs::read_link("/proc/self/ns/mnt").unwrap()
                )
                .status()
                .unwrap()
                .success()
        );
        return;
    }
    assert_ne!(
        fs::read_link("/proc/self/ns/mnt").unwrap().as_os_str(),
        std::env::var_os("KEYVEIL_AUTHORITY_PRIVATE").unwrap()
    );
    assert!(
        Command::new("mount")
            .args(["--make-rprivate", "/"])
            .status()
            .unwrap()
            .success()
    );
    for dir in ["/run", "/etc", "/var"] {
        assert!(
            Command::new("mount")
                .args(["-t", "tmpfs", "-o", "mode=755", "tmpfs", dir])
                .status()
                .unwrap()
                .success()
        );
    }
    fs::write(
        "/etc/passwd",
        "root:x:0:0:fixture:/root:/bin/sh\npolkituser:x:0:0:fixture:/var/lib/polkit-1:/bin/sh\n",
    )
    .unwrap();
    fs::write("/etc/group", "root:x:0:\npolkituser:x:0:\n").unwrap();
    fs::create_dir_all("/var/lib/polkit-1").unwrap();
    fs::create_dir_all("/run/systemd/sessions").unwrap();
    fs::create_dir_all("/run/systemd/users").unwrap();
    let mut bus = Process(
        Command::new("dbus-daemon")
            .args([
                "--config-file=../../crates/daemon/tests/private-session.conf",
                "--nofork",
                "--print-address=1",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let address = address.trim();
    let mut authority = Process(
        Command::new(std::env::var_os("KEYVEIL_POLKITD").unwrap())
            .env("DBUS_SYSTEM_BUS_ADDRESS", address)
            .stdout(Stdio::inherit())
            .spawn()
            .unwrap(),
    );
    let connection = zbus::block_on(Builder::address(address).build()).unwrap();
    let proxy = zbus::block_on(Proxy::new(
        &connection,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    ))
    .unwrap();
    let until = Instant::now() + Duration::from_secs(40);
    loop {
        if zbus::block_on(async {
            zbus::fdo::DBusProxy::new(&connection)
                .await
                .unwrap()
                .name_has_owner("org.freedesktop.PolicyKit1".try_into().unwrap())
                .await
                .unwrap()
        }) {
            break;
        }
        assert!(
            authority.0.try_wait().unwrap().is_none(),
            "Authority exited"
        );
        assert!(Instant::now() < until, "Authority startup timeout");
        std::thread::sleep(Duration::from_millis(20));
    }
    let subject = || {
        (
            "unix-process",
            HashMap::from([
                ("pid", OwnedVariant::from(std::process::id())),
                ("start-time", OwnedVariant::from(0u64)),
                ("uid", OwnedVariant::from(0u32)),
            ]),
        )
    };
    let args = (subject(), "C", "/fixture/Agent");
    zbus::block_on(proxy.call::<_, _, ()>("RegisterAuthenticationAgent", &args)).unwrap();
    assert!(zbus::block_on(proxy.call::<_, _, ()>("RegisterAuthenticationAgent", &args)).is_err());
    let competitor = zbus::block_on(Builder::address(address).build()).unwrap();
    let other = zbus::block_on(Proxy::new(
        &competitor,
        "org.freedesktop.PolicyKit1",
        "/org/freedesktop/PolicyKit1/Authority",
        "org.freedesktop.PolicyKit1.Authority",
    ))
    .unwrap();
    assert!(zbus::block_on(other.call::<_, _, ()>("RegisterAuthenticationAgent", &args)).is_err());
    assert!(
        zbus::block_on(other.call::<_, _, ()>(
            "UnregisterAuthenticationAgent",
            &(subject(), "/fixture/Agent")
        ))
        .is_err()
    );
    zbus::block_on(proxy.call::<_, _, ()>(
        "UnregisterAuthenticationAgent",
        &(subject(), "/fixture/Agent"),
    ))
    .unwrap();
    zbus::block_on(proxy.call::<_, _, ()>("RegisterAuthenticationAgent", &args)).unwrap();
}
