//! Product binary, real GCR exchange and public dummy input on disposable displays only.
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    ptr::null_mut,
    thread,
    time::{Duration, Instant},
};
type Object = *mut c_void;
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> Object;
    fn dlsym(library: Object, name: *const c_char) -> Object;
}
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct Library(Object);
impl Library {
    fn load() -> Self {
        let name = CString::new(std::env::var("KEYVEIL_GCR_LIBRARY").unwrap()).unwrap();
        let value = unsafe { dlopen(name.as_ptr(), 2) };
        assert!(!value.is_null(), "GCR4 load failed");
        Self(value)
    }
    fn symbol(&self, name: &CStr) -> Object {
        let value = unsafe { dlsym(self.0, name.as_ptr()) };
        assert!(!value.is_null(), "missing GCR4 API {name:?}");
        value
    }
}
macro_rules! api {
    ($lib:expr, $name:expr, $ty:ty) => {
        unsafe { std::mem::transmute::<Object, $ty>($lib.symbol($name)) }
    };
}
fn wait_state(root: &Path, expected: &str, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        let mut socket = UnixStream::connect(root.join("keyveil/daemon.sock")).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        socket
            .write_all(b"{\"Status\":{\"watch\":false}}\n")
            .unwrap();
        let mut line = String::new();
        BufReader::new(socket).read_line(&mut line).unwrap();
        if line.contains(&format!("\"state\":\"{expected}\"")) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "run through the disposable wayland --credentials fixture with the product binary and GCR4"]
fn product_answers_cancels_and_recovers_on_isolated_sway() {
    run_product(Scenario::Inputs);
}

#[path = "keyring_product/real_keyring.rs"]
mod real_keyring;

#[test]
#[ignore = "requires the disposable credentials fixture and a test-enabled GNOME Keyring daemon"]
fn product_creates_locks_cancels_and_unlocks_real_keyring() {
    run_product(Scenario::Keyring);
}

enum Scenario {
    Inputs,
    Keyring,
    Confirmation,
    QueuedDisconnect,
}

#[path = "keyring_product/queued_disconnect.rs"]
mod queued_disconnect;

#[test]
#[ignore = "requires the disposable credentials fixture and GCR4 product binary"]
fn product_queued_request_survives_displayed_caller_disconnection() {
    run_product(Scenario::QueuedDisconnect);
}

#[path = "keyring_product/confirm.rs"]
mod confirm;

#[test]
#[ignore = "requires the disposable credentials fixture and GCR4 product binary"]
fn product_confirmation_allow_and_deny() {
    run_product(Scenario::Confirmation);
}

#[test]
#[ignore = "spawned only by the isolated confirmation test"]
fn product_disappearing_client_child() {
    confirm::disappearing_client();
}

fn run_product(scenario: Scenario) {
    let root = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap());
    assert_eq!(
        Some(root.clone().into_os_string()),
        std::env::var_os("KEYVEIL_ISOLATED_RUNTIME")
    );
    assert!(root.starts_with("/tmp"));
    assert!(Path::new(&std::env::var_os("WAYLAND_DISPLAY").unwrap()).starts_with(&root));
    let bus_root = tempfile::tempdir().unwrap();
    let mut bus = Process(
        Command::new("dbus-daemon")
            .arg(concat!(
                "--config-file=",
                env!("CARGO_MANIFEST_DIR"),
                "/../../crates/daemon/tests/private-session.conf"
            ))
            .args(["--nofork", "--print-address=1"])
            .arg(format!(
                "--address=unix:path={}",
                bus_root.path().join("bus").display()
            ))
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let address = address.trim();
    // GIO observes the private address on its first use in this single-test process.
    unsafe {
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", address);
    }
    let binary = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../target/debug/keyveil-keyring")
        .canonicalize()
        .unwrap();
    let mut service = Process(
        Command::new(&binary)
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .spawn()
            .unwrap(),
    );
    let connection = zbus::block_on(zbus::connection::Builder::address(address).build()).unwrap();
    let proxy = zbus::block_on(zbus::fdo::DBusProxy::new(&connection)).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    while !zbus::block_on(
        proxy.name_has_owner("org.gnome.keyring.SystemPrompter".try_into().unwrap()),
    )
    .unwrap()
    {
        assert!(
            service.0.try_wait().unwrap().is_none(),
            "product exited before registration"
        );
        assert!(Instant::now() < deadline, "product did not register");
        thread::sleep(Duration::from_millis(20));
    }
    let lib = Library::load();
    if matches!(scenario, Scenario::QueuedDisconnect) {
        queued_disconnect::exercise(&lib, &root, service.0.id());
        assert!(service.0.try_wait().unwrap().is_none());
        return;
    }
    if matches!(scenario, Scenario::Confirmation) {
        confirm::exercise(&lib, &root);
        return;
    }
    if matches!(scenario, Scenario::Keyring) {
        let (done, deadline) = std::sync::mpsc::channel::<()>();
        let bus_pid = bus.0.id();
        let watchdog = thread::spawn(move || {
            if matches!(
                deadline.recv_timeout(Duration::from_secs(35)),
                Err(std::sync::mpsc::RecvTimeoutError::Timeout)
            ) {
                unsafe extern "C" {
                    fn kill(pid: c_int, signal: c_int) -> c_int;
                }
                // Only the owned disposable bus is stopped on timeout.
                unsafe {
                    kill(bus_pid as c_int, 15);
                }
            }
        });
        real_keyring::exercise(&connection, &root);
        done.send(()).unwrap();
        watchdog.join().unwrap();
        registration_handoff(&connection, &binary, service);
        return;
    }
    let open = api!(
        lib,
        c"gcr_system_prompt_open",
        unsafe extern "C" fn(c_int, Object, *mut Object) -> Object
    );
    let password = api!(
        lib,
        c"gcr_prompt_password_run",
        unsafe extern "C" fn(Object, Object, *mut Object) -> *const c_char
    );
    let new = api!(
        lib,
        c"gcr_prompt_set_password_new",
        unsafe extern "C" fn(Object, c_int)
    );
    let close = api!(
        lib,
        c"gcr_system_prompt_close",
        unsafe extern "C" fn(Object, Object, *mut Object) -> c_int
    );
    let unref = api!(lib, c"g_object_unref", unsafe extern "C" fn(Object));
    let cancellable = api!(lib, c"g_cancellable_new", unsafe extern "C" fn() -> Object);
    let cancel = api!(lib, c"g_cancellable_cancel", unsafe extern "C" fn(Object));
    let free_error = api!(lib, c"g_error_free", unsafe extern "C" fn(Object));
    for (case, marker, expected) in [
        ("unlock", Some("FIXTURE masked"), Some(c"a")),
        ("create", Some("FIXTURE repeat"), Some(c"a")),
        ("lock", Some("FIXTURE keyring-partial"), None),
        ("after-lock", Some("FIXTURE keyring-fresh"), Some(c"b")),
        ("client-cancel", None, None),
        ("after-cancel", Some("FIXTURE keyring-fresh"), Some(c"b")),
    ] {
        assert!(
            wait_state(&root, "idle", Duration::from_secs(10)),
            "display lease did not return before {case}"
        );
        let mut error = null_mut();
        let prompt = unsafe { open(3, null_mut(), &mut error) };
        assert!(
            error.is_null() && !prompt.is_null(),
            "GCR open failed for {case}"
        );
        unsafe {
            new(prompt, (case == "create") as c_int);
        }
        let request = unsafe { cancellable() };
        let pointer = request as usize;
        let runtime = root.clone();
        let (answered, response) = std::sync::mpsc::channel();
        let driver = thread::spawn(move || {
            let active = wait_state(&runtime, "active", Duration::from_secs(15));
            if active {
                thread::sleep(Duration::from_millis(600));
                if let Some(marker) = marker {
                    println!("\n{marker}");
                    std::io::stdout().flush().unwrap();
                    if response.recv_timeout(Duration::from_secs(20)).is_ok() {
                        return;
                    }
                }
            }
            unsafe {
                cancel(pointer as Object);
            }
            assert!(active, "request did not acquire its display lease");
        });
        let result = unsafe { password(prompt, request, &mut error) };
        let _ = answered.send(());
        driver.join().unwrap();
        if let Some(expected) = expected {
            assert!(
                error.is_null() && !result.is_null(),
                "password request failed for {case}"
            );
            assert_eq!(
                unsafe { CStr::from_ptr(result) },
                expected,
                "dummy input mismatch for {case}"
            );
        } else {
            assert!(result.is_null(), "cancelled input escaped for {case}");
            if !error.is_null() {
                unsafe {
                    free_error(error);
                }
                error = null_mut();
            }
        }
        unsafe {
            let closed = close(prompt, null_mut(), &mut error);
            assert!(
                closed != 0 && error.is_null(),
                "GCR close failed for {case}"
            );
            unref(request);
            unref(prompt);
        }
        assert!(
            service.0.try_wait().unwrap().is_none(),
            "product exited after {case}"
        );
        println!("\nKEYVEIL_PRODUCT_COMPLETED:{case}");
    }
    registration_handoff(&connection, &binary, service);
}

fn registration_handoff(connection: &zbus::Connection, binary: &Path, product: Process) {
    drop(product);
    let deadline = Instant::now() + Duration::from_secs(5);
    let proxy = zbus::block_on(zbus::fdo::DBusProxy::new(connection)).unwrap();
    let name = "org.gnome.keyring.SystemPrompter";
    while zbus::block_on(proxy.name_has_owner(name.try_into().unwrap())).unwrap() {
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    zbus::block_on(connection.request_name(name)).unwrap();
    let mut conflict = Process(Command::new(binary).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        if let Some(status) = conflict.0.try_wait().unwrap() {
            assert!(!status.success(), "product replaced the existing prompter");
            break;
        }
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(
        zbus::block_on(proxy.get_name_owner(name.try_into().unwrap()))
            .unwrap()
            .as_str(),
        connection.unique_name().unwrap().as_str()
    );
    assert!(zbus::block_on(connection.release_name(name)).unwrap());
    let mut restored = Process(Command::new(binary).spawn().unwrap());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !zbus::block_on(proxy.name_has_owner(name.try_into().unwrap())).unwrap() {
        assert!(restored.0.try_wait().unwrap().is_none());
        assert!(Instant::now() < deadline);
        thread::sleep(Duration::from_millis(20));
    }
    println!("\nKEYVEIL_PRODUCT_COMPLETED:registration-handoff");
}
