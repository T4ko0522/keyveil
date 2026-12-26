//! Exercises only a private bus; never connects to the desktop session.
use std::{
    io::{BufRead, BufReader},
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
#[test]
fn registers_without_replacing_an_owner_and_releases_on_termination() {
    let mut bus = Process(
        Command::new("dbus-daemon")
            .args([
                "--config-file=../daemon/tests/private-session.conf",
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
    let connection = zbus::blocking::connection::Builder::address(address.trim())
        .unwrap()
        .build()
        .unwrap();
    let proxy = zbus::blocking::fdo::DBusProxy::new(&connection).unwrap();
    let root = tempfile::tempdir().unwrap();
    let spawn = || {
        Process(
            Command::new(env!("CARGO_BIN_EXE_keyveil-keyring"))
                .env("DBUS_SESSION_BUS_ADDRESS", address.trim())
                .env("HOME", root.path())
                .env("XDG_RUNTIME_DIR", root.path())
                .env_remove("WAYLAND_DISPLAY")
                .env_remove("DISPLAY")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap(),
        )
    };
    let mut first = spawn();
    let deadline = Instant::now() + Duration::from_secs(5);
    let name: zbus::names::BusName<'_> = "org.gnome.keyring.SystemPrompter".try_into().unwrap();
    while !proxy.name_has_owner(name.clone()).unwrap() {
        assert!(
            first.0.try_wait().unwrap().is_none(),
            "prompter exited before registration"
        );
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    independent_requests(address.trim());
    real_gcr_client(address.trim(), root.path());
    let owner = proxy.get_name_owner(name.clone()).unwrap();
    let mut second = spawn();
    let deadline = Instant::now() + Duration::from_secs(5);
    while second.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!second.0.wait().unwrap().success());
    assert_eq!(proxy.get_name_owner(name.clone()).unwrap(), owner);
    unsafe {
        libc::kill(first.0.id() as i32, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while first.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(first.0.wait().unwrap().success());
    assert!(!proxy.name_has_owner(name.clone()).unwrap());
}

#[derive(Clone)]
struct Callback(std::sync::Arc<std::sync::atomic::AtomicUsize>);
#[zbus::interface(name = "org.gnome.keyring.internal.Prompter.Callback")]
impl Callback {
    fn prompt_ready(
        &self,
        _reply: &str,
        _properties: std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
        _exchange: &str,
    ) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    fn prompt_done(&self) {}
}
fn independent_requests(address: &str) {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let counts = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
    let connect = |count| {
        zbus::blocking::connection::Builder::address(address)
            .unwrap()
            .serve_at("/test/callback", Callback(count))
            .unwrap()
            .build()
            .unwrap()
    };
    let first = connect(counts[0].clone());
    let next = connect(counts[1].clone());
    let request = |connection: &zbus::blocking::Connection, method| {
        connection
            .call_method(
                Some("org.gnome.keyring.SystemPrompter"),
                "/org/gnome/keyring/Prompter",
                Some("org.gnome.keyring.internal.Prompter"),
                method,
                &(zbus::zvariant::ObjectPath::try_from("/test/callback").unwrap(),),
            )
            .unwrap_or_else(|error| panic!("{method}: {error}"));
    };
    let ready = |count: &AtomicUsize| {
        let deadline = Instant::now() + Duration::from_secs(3);
        while count.load(Ordering::SeqCst) == 0 {
            assert!(
                Instant::now() < deadline,
                "independent request did not become ready"
            );
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    request(&first, "BeginPrompting");
    ready(&counts[0]);
    request(&next, "BeginPrompting");
    first.close().unwrap();
    ready(&counts[1]);
    let perform = |connection: &zbus::blocking::Connection| {
        connection
            .call_method(
                Some("org.gnome.keyring.SystemPrompter"),
                "/org/gnome/keyring/Prompter",
                Some("org.gnome.keyring.internal.Prompter"),
                "PerformPrompt",
                &(
                    zbus::zvariant::ObjectPath::try_from("/test/callback").unwrap(),
                    "password",
                    std::collections::HashMap::<String, zbus::zvariant::Value<'_>>::new(),
                    "",
                ),
            )
            .unwrap_err()
            .to_string()
    };
    assert!(perform(&next).contains("Invalid secret exchange received"));
    let outsider = connect(Arc::new(AtomicUsize::new(0)));
    assert!(perform(&outsider).contains("Not begun prompting for this prompt callback"));
    request(&next, "StopPrompting");
    assert!(perform(&next).contains("Not begun prompting for this prompt callback"));
}

#[test]
#[ignore = "exec-only helper for the private-bus parent"]
fn isolated_real_gcr_client() {
    if std::env::var_os("KEYVEIL_PRIVATE_GCR_CLIENT").is_none() {
        return;
    }
    use std::{
        ffi::{CStr, c_char, c_void},
        ptr::null_mut,
    };
    type Ptr = *mut c_void;
    let library = unsafe { libc::dlopen(c"libgcr-4.so.4".as_ptr(), libc::RTLD_NOW) };
    assert!(!library.is_null());
    macro_rules! symbol {
        ($name:literal, $ty:ty) => {{
            let name = CStr::from_bytes_with_nul(concat!($name, "\0").as_bytes()).unwrap();
            let ptr = unsafe { libc::dlsym(library, name.as_ptr()) };
            assert!(!ptr.is_null());
            unsafe { std::mem::transmute::<Ptr, $ty>(ptr) }
        }};
    }
    let open = symbol!(
        "gcr_system_prompt_open",
        unsafe extern "C" fn(i32, Ptr, *mut Ptr) -> Ptr
    );
    let title = symbol!(
        "gcr_prompt_set_title",
        unsafe extern "C" fn(Ptr, *const c_char)
    );
    let new = symbol!(
        "gcr_prompt_set_password_new",
        unsafe extern "C" fn(Ptr, i32)
    );
    let password = symbol!(
        "gcr_prompt_password_run",
        unsafe extern "C" fn(Ptr, Ptr, *mut Ptr) -> *const c_char
    );
    let confirm = symbol!(
        "gcr_prompt_confirm_run",
        unsafe extern "C" fn(Ptr, Ptr, *mut Ptr) -> i32
    );
    let close = symbol!(
        "gcr_system_prompt_close",
        unsafe extern "C" fn(Ptr, Ptr, *mut Ptr) -> i32
    );
    let unref = symbol!("g_object_unref", unsafe extern "C" fn(Ptr));
    unsafe {
        let mut error = null_mut();
        let prompt = open(3, null_mut(), &mut error);
        assert!(error.is_null() && !prompt.is_null());
        title(prompt, c"Public isolated fixture".as_ptr());
        for create in [0, 1] {
            new(prompt, create);
            assert!(password(prompt, null_mut(), &mut error).is_null());
            assert!(
                error.is_null(),
                "unavailable UI must cancel without returning input"
            );
        }
        assert_eq!(confirm(prompt, null_mut(), &mut error), 0);
        assert!(error.is_null());
        assert_ne!(close(prompt, null_mut(), &mut error), 0);
        assert!(error.is_null());
        unref(prompt);
    }
    println!("KEYVEIL_REAL_GCR_COMPLETED");
}
fn real_gcr_client(address: &str, root: &std::path::Path) {
    let output = tempfile::tempfile().unwrap();
    let mut client = Process(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "isolated_real_gcr_client",
                "--ignored",
                "--nocapture",
            ])
            .env("KEYVEIL_PRIVATE_GCR_CLIENT", "1")
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("HOME", root)
            .env("XDG_RUNTIME_DIR", root)
            .env_remove("DISPLAY")
            .env_remove("WAYLAND_DISPLAY")
            .stdout(output.try_clone().unwrap())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_secs(15);
    while client.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline, "real GCR client timed out");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut text = String::new();
    use std::io::{Read, Seek};
    let mut output = output;
    output.rewind().unwrap();
    output.read_to_string(&mut text).unwrap();
    assert!(client.0.wait().unwrap().success(), "{text}");
    assert!(
        text.lines().any(|line| line == "running 1 test")
            && text
                .lines()
                .any(|line| line == "KEYVEIL_REAL_GCR_COMPLETED")
            && text
                .lines()
                .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;")),
        "{text}"
    );
}
