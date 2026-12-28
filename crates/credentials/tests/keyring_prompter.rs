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
fn private_ui_mode_is_rejected_before_reading_a_request() {
    use std::os::{fd::OwnedFd, unix::net::UnixStream};
    let (_socket, input) = UnixStream::pair().unwrap();
    let mut child = Process(
        Command::new(env!("CARGO_BIN_EXE_keyveil-keyring"))
            .arg("--internal-ui")
            .stdin(OwnedFd::from(input))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let deadline = Instant::now() + Duration::from_millis(500);
    let status = loop {
        if let Some(status) = child.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "internal UI accepted an external socket"
        );
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(!status.success());
}
#[test]
fn registers_without_replacing_an_owner_and_releases_on_termination() {
    zbus::block_on(registration());
}
async fn registration() {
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
    let connection = zbus::connection::Builder::address(address.trim())
        .build()
        .await
        .unwrap();
    let proxy = zbus::fdo::DBusProxy::new(&connection).await.unwrap();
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
    while !proxy.name_has_owner(name.clone()).await.unwrap() {
        assert!(
            first.0.try_wait().unwrap().is_none(),
            "prompter exited before registration"
        );
        assert!(Instant::now() < deadline);
        zruntime::SharedRuntime::current()
            .unwrap()
            .sleep(Duration::from_millis(10))
            .await;
    }
    independent_requests(address.trim()).await;
    real_gcr_client(address.trim(), root.path()).await;
    let owner = proxy.get_name_owner(name.clone()).await.unwrap();
    let mut second = spawn();
    let deadline = Instant::now() + Duration::from_secs(5);
    while second.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline);
        zruntime::SharedRuntime::current()
            .unwrap()
            .sleep(Duration::from_millis(10))
            .await;
    }
    assert!(!second.0.wait().unwrap().success());
    assert_eq!(proxy.get_name_owner(name.clone()).await.unwrap(), owner);
    unsafe {
        libc::kill(first.0.id() as i32, libc::SIGTERM);
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while first.0.try_wait().unwrap().is_none() {
        assert!(Instant::now() < deadline);
        zruntime::SharedRuntime::current()
            .unwrap()
            .sleep(Duration::from_millis(10))
            .await;
    }
    assert!(first.0.wait().unwrap().success());
    assert!(!proxy.name_has_owner(name.clone()).await.unwrap());
}

#[derive(Clone)]
struct Callback(std::sync::Arc<std::sync::atomic::AtomicUsize>);
#[zbus::interface(name = "org.gnome.keyring.internal.Prompter.Callback")]
impl Callback {
    fn prompt_ready(
        &self,
        _reply: &str,
        _properties: std::collections::HashMap<String, zbus::OwnedVariant>,
        _exchange: &str,
    ) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    fn prompt_done(&self) {}
}
async fn independent_requests(address: &str) {
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    let counts = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
    async fn connect(address: &str, count: Arc<AtomicUsize>) -> zbus::Connection {
        zbus::connection::Builder::address(address)
            .serve_at("/test/callback", Callback(count))
            .build()
            .await
            .unwrap()
    }
    let first = connect(address, counts[0].clone()).await;
    let next = connect(address, counts[1].clone()).await;
    async fn request(connection: &zbus::Connection, method: &str) {
        connection
            .call_method(
                Some("org.gnome.keyring.SystemPrompter"),
                "/org/gnome/keyring/Prompter",
                Some("org.gnome.keyring.internal.Prompter"),
                method,
                &(zbus::ObjectPath::try_from("/test/callback").unwrap(),),
            )
            .await
            .unwrap_or_else(|error| panic!("{method}: {error}"));
    }
    async fn ready(count: &AtomicUsize) {
        let deadline = Instant::now() + Duration::from_secs(3);
        while count.load(Ordering::SeqCst) == 0 {
            assert!(
                Instant::now() < deadline,
                "independent request did not become ready"
            );
            zruntime::SharedRuntime::current()
                .unwrap()
                .sleep(Duration::from_millis(5))
                .await;
        }
    }
    request(&first, "BeginPrompting").await;
    ready(&counts[0]).await;
    request(&next, "BeginPrompting").await;
    first.close().await.unwrap();
    ready(&counts[1]).await;
    async fn perform(connection: &zbus::Connection) -> String {
        connection
            .call_method(
                Some("org.gnome.keyring.SystemPrompter"),
                "/org/gnome/keyring/Prompter",
                Some("org.gnome.keyring.internal.Prompter"),
                "PerformPrompt",
                &(
                    zbus::ObjectPath::try_from("/test/callback").unwrap(),
                    "password",
                    std::collections::HashMap::<String, zbus::Variant<'_>>::new(),
                    "",
                ),
            )
            .await
            .unwrap_err()
            .to_string()
    }
    assert!(
        perform(&next)
            .await
            .contains("Invalid secret exchange received")
    );
    let outsider = connect(address, Arc::new(AtomicUsize::new(0))).await;
    assert!(
        perform(&outsider)
            .await
            .contains("Not begun prompting for this prompt callback")
    );
    request(&next, "StopPrompting").await;
    assert!(
        perform(&next)
            .await
            .contains("Not begun prompting for this prompt callback")
    );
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
async fn real_gcr_client(address: &str, root: &std::path::Path) {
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
        zruntime::SharedRuntime::current()
            .unwrap()
            .sleep(Duration::from_millis(10))
            .await;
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
