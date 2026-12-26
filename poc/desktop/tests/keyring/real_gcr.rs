use super::*;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{null, null_mut};

#[test]
#[ignore = "requires KEYVEIL_GCR_LIBRARY pointing to libgcr-base-3.so.1 or libgcr-4.so.4"]
fn standard_library_dummy_input_on_private_bus() {
    run_private_child(false);
}

#[test]
#[ignore = "upstream GCR regression reproducer: queued callback does not resume after active caller disconnect"]
fn queued_callback_resumes_after_active_caller_disconnect() {
    run_private_child(true);
}

#[test]
#[ignore = "requires KEYVEIL_GCR_LIBRARY; uses real GCR with a dummy prompt type"]
fn independent_requests_survive_caller_disconnect() {
    run_private_child_mode(false, true);
}

fn run_private_child(queued: bool) {
    run_private_child_mode(queued, false);
}

fn run_private_child_mode(queued: bool, independent: bool) {
    let bus = PrivateBus::start();
    let root = tempfile::tempdir().unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "real_gcr::isolated_child",
            "--ignored",
            "--nocapture",
        ])
        .env("KEYVEIL_GCR_CHILD", "1")
        .env("KEYVEIL_GCR_QUEUED", if queued { "1" } else { "0" })
        .env(
            "KEYVEIL_GCR_INDEPENDENT",
            if independent { "1" } else { "0" },
        )
        .env("DBUS_SESSION_BUS_ADDRESS", bus.address.trim())
        .env("HOME", root.path())
        .env("XDG_RUNTIME_DIR", root.path())
        .env("XDG_DATA_HOME", root.path())
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY");
    run_one_child(&mut command, 20, "gcr");
}

#[test]
#[ignore = "spawned only by the private-bus parent"]
fn isolated_child() {
    if std::env::var("KEYVEIL_GCR_CHILD").as_deref() != Ok("1") {
        return;
    }
    // All GIO session-bus lookup occurs after exec with the private address.
    let api = Library::open();
    if std::env::var("KEYVEIL_GCR_INDEPENDENT").as_deref() == Ok("1") {
        unsafe { independent::round_trip(&api) };
    } else {
        unsafe { round_trip(&api) };
    }
    println!("\nKEYVEIL_CHILD_COMPLETED:gcr");
}

// These are the upstream C ABI declarations, not a replacement secret exchange.
// GCR's exported mock only supplies the UI response. SystemPrompter and
// SystemPrompt still perform the standard library's real D-Bus exchange.
type Object = *mut c_void;
type Error = *mut c_void;
#[link(name = "dl")]
unsafe extern "C" {
    fn dlopen(path: *const c_char, flags: c_int) -> Object;
    fn dlsym(handle: Object, name: *const c_char) -> Object;
    fn dlerror() -> *const c_char;
}
struct Library(Object);
impl Library {
    fn open() -> Self {
        let path =
            CString::new(std::env::var("KEYVEIL_GCR_LIBRARY").expect("set KEYVEIL_GCR_LIBRARY"))
                .unwrap();
        let handle = unsafe { dlopen(path.as_ptr(), 2) };
        assert!(!handle.is_null(), "GCR load: {:?}", unsafe {
            CStr::from_ptr(dlerror())
        });
        Self(handle)
    }
    fn symbol(&self, name: &CStr) -> Object {
        let symbol = unsafe { dlsym(self.0, name.as_ptr()) };
        assert!(!symbol.is_null(), "missing GCR symbol {name:?}");
        symbol
    }
}
macro_rules! api {
    ($lib:expr, $name:literal, $ty:ty) => {
        unsafe { std::mem::transmute::<Object, $ty>($lib.symbol(c!($name))) }
    };
}
macro_rules! c {
    ($name:literal) => {
        CStr::from_bytes_with_nul(concat!($name, "\0").as_bytes()).unwrap()
    };
}

#[path = "independent.rs"]
mod independent;
#[path = "ui.rs"]
mod ui;

unsafe fn round_trip(lib: &Library) {
    let start = api!(
        lib,
        "gcr_mock_prompter_start",
        unsafe extern "C" fn() -> *const c_char
    );
    let stop = api!(lib, "gcr_mock_prompter_stop", unsafe extern "C" fn());
    let open = api!(
        lib,
        "gcr_system_prompt_open_for_prompter",
        unsafe extern "C" fn(*const c_char, c_int, Object, *mut Error) -> Object
    );
    let password = api!(
        lib,
        "gcr_prompt_password_run",
        unsafe extern "C" fn(Object, Object, *mut Error) -> *const c_char
    );
    let expect_password = api!(
        lib,
        "gcr_mock_prompter_expect_password_ok",
        unsafe extern "C" fn(*const c_char, *const c_char, ...)
    );
    let password_new = api!(
        lib,
        "gcr_prompt_set_password_new",
        unsafe extern "C" fn(Object, c_int)
    );
    let expect_confirm = api!(
        lib,
        "gcr_mock_prompter_expect_confirm_ok",
        unsafe extern "C" fn(*const c_char, ...)
    );
    let confirm = api!(
        lib,
        "gcr_prompt_confirm_run",
        unsafe extern "C" fn(Object, Object, *mut Error) -> c_int
    );
    let expect_cancel = api!(
        lib,
        "gcr_mock_prompter_expect_password_cancel",
        unsafe extern "C" fn()
    );
    let close = api!(
        lib,
        "gcr_system_prompt_close",
        unsafe extern "C" fn(Object, Object, *mut Error) -> c_int
    );
    let unref = api!(lib, "g_object_unref", unsafe extern "C" fn(Object));
    let expecting = api!(
        lib,
        "gcr_mock_prompter_is_expecting",
        unsafe extern "C" fn() -> c_int
    );
    let session_bus = api!(
        lib,
        "g_bus_get_sync",
        unsafe extern "C" fn(c_int, Object, *mut Error) -> Object
    );
    let is_prompting = api!(
        lib,
        "gcr_mock_prompter_is_prompting",
        unsafe extern "C" fn() -> c_int
    );
    let mut error: Error = null_mut();
    unsafe {
        let name = start();
        assert!(!name.is_null());
        let destination = CStr::from_ptr(name).to_str().unwrap();
        let prompt = open(name, 2, null_mut(), &mut error);
        assert!(error.is_null());
        assert!(!prompt.is_null());
        let session = session_bus(2, null_mut(), &mut error);
        assert!(error.is_null());
        assert!(!session.is_null());
        // Establish that p0 is this live request before testing other senders
        // and later revocation; an unknown path would fail before this check.
        assert_gio_callback_error(
            lib,
            session,
            name,
            c"/org/gnome/keyring/Prompt/p0",
            "Invalid secret exchange received",
        );
        assert_gio_callback_error(
            lib,
            session,
            name,
            c"/test/wrong_callback",
            "Not begun prompting for this prompt callback",
        );
        for new in [0, 1] {
            password_new(prompt, new);
            expect_password(
                c"public-fixture-input".as_ptr(),
                c"password-new".as_ptr(),
                new,
                null::<c_char>(),
            );
            let value = password(prompt, null_mut(), &mut error);
            assert!(error.is_null());
            assert!(!value.is_null());
            assert_eq!(CStr::from_ptr(value), c"public-fixture-input");
        }
        expect_confirm(null());
        assert_eq!(confirm(prompt, null_mut(), &mut error), 1);
        assert!(error.is_null());
        expect_cancel();
        assert!(password(prompt, null_mut(), &mut error).is_null());
        assert!(error.is_null());

        // The first standard SystemPrompt in this fresh process uses p0.
        // A second connection may not address its callback, even while live.
        let outsider =
            Builder::address(std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap().as_str())
                .unwrap()
                .build()
                .unwrap();
        assert_unknown_callback(&outsider, destination, "/org/gnome/keyring/Prompt/p0");
        assert_ne!(close(prompt, null_mut(), &mut error), 0);
        assert!(error.is_null());
        // Same connection as SystemPrompt, but the callback has been removed.
        assert_gio_callback_error(
            lib,
            session,
            name,
            c"/org/gnome/keyring/Prompt/p0",
            "Not begun prompting for this prompt callback",
        );
        unref(prompt);
        assert_eq!(expecting(), 0);
        caller_disappearance_and_recovery(destination, is_prompting, Handoff::Fresh);
        caller_disappearance_and_recovery(destination, is_prompting, Handoff::ExplicitStop);
        if std::env::var("KEYVEIL_GCR_QUEUED").as_deref() == Ok("1") {
            caller_disappearance_and_recovery(destination, is_prompting, Handoff::Disconnect);
        }
        // Explicitly cancel the pending input when its requesting GIO
        // connection closes, as an adapter must do for a revoked request.
        let pending = open(name, 2, null_mut(), &mut error);
        assert!(error.is_null());
        assert!(!pending.is_null());
        interrupted_input(lib, pending, session);
        unref(pending);
        unref(session);
        stop();
    }
}

unsafe fn interrupted_input(lib: &Library, prompt: Object, session: Object) {
    let delay = api!(
        lib,
        "gcr_mock_prompter_set_delay_msec",
        unsafe extern "C" fn(u32)
    );
    let expect = api!(
        lib,
        "gcr_mock_prompter_expect_password_ok",
        unsafe extern "C" fn(*const c_char, *const c_char, ...)
    );
    let password = api!(
        lib,
        "gcr_prompt_password_run",
        unsafe extern "C" fn(Object, Object, *mut Error) -> *const c_char
    );
    let close = api!(
        lib,
        "g_dbus_connection_close_sync",
        unsafe extern "C" fn(Object, Object, *mut Error) -> c_int
    );
    let free_error = api!(lib, "g_error_free", unsafe extern "C" fn(Error));
    let new_cancellable = api!(lib, "g_cancellable_new", unsafe extern "C" fn() -> Object);
    let cancel = api!(lib, "g_cancellable_cancel", unsafe extern "C" fn(Object));
    let unref = api!(lib, "g_object_unref", unsafe extern "C" fn(Object));
    let expecting = api!(
        lib,
        "gcr_mock_prompter_is_expecting",
        unsafe extern "C" fn() -> c_int
    );
    unsafe {
        delay(500);
        expect(c"public-delayed-input".as_ptr(), null());
        let connection_address = session as usize;
        let cancellable = new_cancellable();
        let cancellation_address = cancellable as usize;
        let closer = std::thread::spawn(move || {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
            while expecting() != 0 {
                assert!(
                    std::time::Instant::now() < deadline,
                    "dummy input did not start"
                );
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
            let mut error = null_mut();
            assert_ne!(
                close(connection_address as Object, null_mut(), &mut error),
                0
            );
            assert!(error.is_null());
            cancel(cancellation_address as Object);
        });
        let mut error = null_mut();
        let value = password(prompt, cancellable, &mut error);
        closer.join().unwrap();
        unref(cancellable);
        assert!(value.is_null(), "disconnected request returned dummy input");
        if !error.is_null() {
            free_error(error);
        }
    }
}

unsafe fn assert_gio_callback_error(
    lib: &Library,
    session: Object,
    destination: *const c_char,
    path: &CStr,
    expected: &str,
) {
    let parse = api!(
        lib,
        "g_variant_parse",
        unsafe extern "C" fn(Object, *const c_char, *const c_char, Object, *mut Error) -> Object
    );
    let call = api!(
        lib,
        "g_dbus_connection_call_sync",
        unsafe extern "C" fn(
            Object,
            *const c_char,
            *const c_char,
            *const c_char,
            *const c_char,
            Object,
            Object,
            c_int,
            c_int,
            Object,
            *mut Error,
        ) -> Object
    );
    let free_error = api!(lib, "g_error_free", unsafe extern "C" fn(Error));
    let mut error = null_mut();
    let text = CString::new(format!(
        "(objectpath '{}', 'password', @a{{sv}} {{}}, '')",
        path.to_str().unwrap()
    ))
    .unwrap();
    unsafe {
        let parameters = parse(null_mut(), text.as_ptr(), null(), null_mut(), &mut error);
        assert!(error.is_null());
        let reply = call(
            session,
            destination,
            c"/org/gnome/keyring/Prompter".as_ptr(),
            c"org.gnome.keyring.internal.Prompter".as_ptr(),
            c"PerformPrompt".as_ptr(),
            parameters,
            null_mut(),
            0,
            2000,
            null_mut(),
            &mut error,
        );
        assert!(reply.is_null());
        assert!(!error.is_null());
        #[repr(C)]
        struct GError {
            domain: u32,
            code: c_int,
            message: *const c_char,
        }
        let message = CStr::from_ptr((error as *const GError).as_ref().unwrap().message)
            .to_str()
            .unwrap();
        assert!(message.contains(expected), "{message}");
        free_error(error);
    }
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

enum Handoff {
    Fresh,
    ExplicitStop,
    Disconnect,
}

fn caller_disappearance_and_recovery(
    destination: &str,
    is_prompting: unsafe extern "C" fn() -> c_int,
    handoff: Handoff,
) {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
    let first_ready = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let next_ready = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let connect = |ready| {
        Builder::address(address.as_str())
            .unwrap()
            .serve_at("/test/callback", Callback(ready))
            .unwrap()
            .build()
            .unwrap()
    };
    let first = connect(first_ready.clone());
    let next = connect(next_ready.clone());
    let request = |connection: &Connection, method: &str| {
        connection
            .call_method(
                Some(destination),
                "/org/gnome/keyring/Prompter",
                Some("org.gnome.keyring.internal.Prompter"),
                method,
                &(zbus::zvariant::ObjectPath::try_from("/test/callback").unwrap(),),
            )
            .unwrap();
    };
    let wait_ready = |ready: &std::sync::atomic::AtomicUsize| {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while ready.load(std::sync::atomic::Ordering::SeqCst) == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "callback did not become ready"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    let wait_idle = || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while unsafe { is_prompting() } != 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "disconnected caller's prompt remained live"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    };
    request(&first, "BeginPrompting");
    wait_ready(&first_ready);
    if matches!(handoff, Handoff::Fresh) {
        assert_unknown_callback(&next, destination, "/test/callback");
        first.close().unwrap();
        wait_idle();
        request(&next, "BeginPrompting");
    } else {
        // Compare the same two queued callers. Do not send an early PerformPrompt
        // or require an observable idle period between successive prompts.
        request(&next, "BeginPrompting");
        assert_eq!(next_ready.load(std::sync::atomic::Ordering::SeqCst), 0);
        if matches!(handoff, Handoff::ExplicitStop) {
            request(&first, "StopPrompting");
        } else {
            first.close().unwrap();
        }
    }
    wait_ready(&next_ready);
    next.close().unwrap();
    wait_idle();
}

fn assert_unknown_callback(connection: &Connection, destination: &str, path: &str) {
    let result = connection.call_method(
        Some(destination),
        "/org/gnome/keyring/Prompter",
        Some("org.gnome.keyring.internal.Prompter"),
        "PerformPrompt",
        &(
            zbus::zvariant::ObjectPath::try_from(path).unwrap(),
            "password",
            std::collections::HashMap::<String, zbus::zvariant::Value<'_>>::new(),
            "",
        ),
    );
    let error = result.unwrap_err().to_string();
    assert!(
        error.contains("Not begun prompting for this prompt callback"),
        "{error}"
    );
}

#[path = "real_keyring.rs"]
mod real_keyring;

#[test]
fn child_report_requires_exactly_one_completed_test() {
    assert!(!valid_child_report(
        "running 0 tests\ntest result: ok. 0 passed; 0 failed; 0 ignored;",
        "fixture"
    ));
    assert!(!valid_child_report(
        "running 1 test\ntest result: ok. 1 passed; 0 failed; 0 ignored;",
        "fixture"
    ));
    assert!(valid_child_report(
        "running 1 test\nKEYVEIL_CHILD_COMPLETED:fixture\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured;",
        "fixture"
    ));
}
fn valid_child_report(output: &str, name: &str) -> bool {
    output.lines().any(|line| line == "running 1 test")
        && output
            .lines()
            .any(|line| line == format!("KEYVEIL_CHILD_COMPLETED:{name}"))
        && output
            .lines()
            .any(|line| line.starts_with("test result: ok. 1 passed; 0 failed; 0 ignored;"))
}

fn run_one_child(command: &mut Command, seconds: u64, name: &str) {
    use std::io::{Read, Seek};
    // A file avoids pipe backpressure while retaining bounded child execution.
    let mut stdout = tempfile::tempfile().unwrap();
    let mut child = command.stdout(stdout.try_clone().unwrap()).spawn().unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(seconds);
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        if std::time::Instant::now() >= deadline {
            child.kill().unwrap();
            child.wait().unwrap();
            panic!("{name} child timed out");
        }
        std::thread::sleep(std::time::Duration::from_millis(10));
    };
    stdout.rewind().unwrap();
    let mut output = String::new();
    stdout.read_to_string(&mut output).unwrap();
    assert!(status.success(), "{name} child failed: {output}");
    assert!(
        valid_child_report(&output, name),
        "{name} child did not complete exactly one test: {output}"
    );
}

#[test]
fn zero_test_and_gated_child_processes_are_rejected() {
    for filter in ["does_not_exist", "real_gcr::isolated_child"] {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args(["--exact", filter, "--ignored"])
            .env_remove("KEYVEIL_GCR_CHILD");
        assert!(
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run_one_child(
                &mut command,
                5,
                "gcr"
            )))
            .is_err()
        );
    }
}
