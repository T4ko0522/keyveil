//! GCR owns the standard exchange. Each request can independently wait for a UI.
use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

pub(super) struct Prompter {
    pub(super) destination: String,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Prompter {
    pub(super) fn start(lib: &Library) -> Self {
        let prompt_type = api!(
            lib,
            "_gcr_mock_prompt_get_type",
            unsafe extern "C" fn() -> usize
        );
        Self::with_prompt_type(lib, unsafe { prompt_type() })
    }

    pub(super) fn with_prompt_type(lib: &Library, prompt_type: usize) -> Self {
        let context_new = api!(lib, "g_main_context_new", unsafe extern "C" fn() -> Object);
        let push = api!(
            lib,
            "g_main_context_push_thread_default",
            unsafe extern "C" fn(Object)
        );
        let pop = api!(
            lib,
            "g_main_context_pop_thread_default",
            unsafe extern "C" fn(Object)
        );
        let iterate = api!(
            lib,
            "g_main_context_iteration",
            unsafe extern "C" fn(Object, c_int) -> c_int
        );
        let context_unref = api!(lib, "g_main_context_unref", unsafe extern "C" fn(Object));
        let connect = api!(
            lib,
            "g_dbus_connection_new_for_address_sync",
            unsafe extern "C" fn(*const c_char, c_int, Object, Object, *mut Error) -> Object
        );
        let name = api!(
            lib,
            "g_dbus_connection_get_unique_name",
            unsafe extern "C" fn(Object) -> *const c_char
        );
        let close = api!(
            lib,
            "g_dbus_connection_close_sync",
            unsafe extern "C" fn(Object, Object, *mut Error) -> c_int
        );
        let new = api!(
            lib,
            "gcr_system_prompter_new",
            unsafe extern "C" fn(c_int, usize) -> Object
        );
        let register = api!(
            lib,
            "gcr_system_prompter_register",
            unsafe extern "C" fn(Object, Object)
        );
        let unregister = api!(
            lib,
            "gcr_system_prompter_unregister",
            unsafe extern "C" fn(Object, c_int)
        );
        let unref = api!(lib, "g_object_unref", unsafe extern "C" fn(Object));
        let address = CString::new(std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap()).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = stop.clone();
        let (send, receive) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || unsafe {
            let context = context_new();
            push(context);
            let mut error = null_mut();
            // AUTHENTICATION_CLIENT | MESSAGE_BUS_CONNECTION.
            let connection = connect(address.as_ptr(), 1 | 8, null_mut(), null_mut(), &mut error);
            assert!(error.is_null());
            assert!(!connection.is_null());
            // MULTIPLE keeps transport requests independent. The adapter must
            // serialize actual input through Keyveil's display ownership.
            let prompter = new(1, prompt_type);
            register(prompter, connection);
            send.send(
                CStr::from_ptr(name(connection))
                    .to_str()
                    .unwrap()
                    .to_owned(),
            )
            .unwrap();
            while !thread_stop.load(Ordering::Acquire) {
                iterate(context, 0);
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            unregister(prompter, 0);
            unref(prompter);
            assert_ne!(close(connection, null_mut(), &mut error), 0);
            assert!(error.is_null());
            unref(connection);
            while iterate(context, 0) != 0 {}
            pop(context);
            context_unref(context);
        });
        Self {
            destination: receive
                .recv_timeout(std::time::Duration::from_secs(3))
                .unwrap(),
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Prompter {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        self.thread.take().unwrap().join().unwrap();
    }
}

fn ready(count: &AtomicUsize) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
    while count.load(Ordering::SeqCst) == 0 {
        assert!(
            std::time::Instant::now() < deadline,
            "independent callback remained blocked"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
}

pub(super) unsafe fn round_trip(lib: &Library) {
    let start = api!(
        lib,
        "gcr_mock_prompter_start",
        unsafe extern "C" fn() -> *const c_char
    );
    let stop = api!(lib, "gcr_mock_prompter_stop", unsafe extern "C" fn());
    let prompting = api!(
        lib,
        "gcr_mock_prompter_is_prompting",
        unsafe extern "C" fn() -> c_int
    );
    unsafe {
        start();
    }
    {
        let service = Prompter::start(lib);
        let address = std::env::var("DBUS_SESSION_BUS_ADDRESS").unwrap();
        let counts = [Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0))];
        let connect = |count| {
            Builder::address(address.as_str())
                .unwrap()
                .serve_at("/test/callback", Callback(count))
                .unwrap()
                .build()
                .unwrap()
        };
        let first = connect(counts[0].clone());
        let next = connect(counts[1].clone());
        let request = |connection: &Connection, method: &str| {
            connection
                .call_method(
                    Some(service.destination.as_str()),
                    "/org/gnome/keyring/Prompter",
                    Some("org.gnome.keyring.internal.Prompter"),
                    method,
                    &(zbus::zvariant::ObjectPath::try_from("/test/callback").unwrap(),),
                )
                .unwrap()
        };
        request(&first, "BeginPrompting");
        ready(&counts[0]);
        request(&next, "BeginPrompting");
        first.close().unwrap();
        ready(&counts[1]);
        // The surviving sender retains its own callback after the other ends.
        let error = next
            .call_method(
                Some(service.destination.as_str()),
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
            .to_string();
        assert!(
            error.contains("Invalid secret exchange received"),
            "{error}"
        );
        let outsider = connect(Arc::new(AtomicUsize::new(0)));
        assert_unknown_callback(&outsider, &service.destination, "/test/callback");
        request(&next, "StopPrompting");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while unsafe { prompting() } != 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "closed requests retained prompts"
            );
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
    unsafe {
        stop();
    }
}
