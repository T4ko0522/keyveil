//! Isolated GObject adapter. The inherited test type stores public properties;
//! passwords and confirmations use Keyveil, with GCR's standard exchange.
use super::*;
use keyveil_credentials::display::{RuneUi, keyring};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};
use zeroize::Zeroizing;

static LIBRARY: OnceLock<usize> = OnceLock::new();
static WORKERS: Mutex<Vec<std::thread::JoinHandle<()>>> = Mutex::new(Vec::new());
fn library() -> Library {
    Library(*LIBRARY.get().unwrap() as Object)
}

struct State {
    closed: Arc<AtomicBool>,
    value: Mutex<Option<Box<Reply>>>,
}
struct Reply {
    value: Zeroizing<Vec<u8>>,
    _session: keyring::Session,
}
struct PendingReply {
    answer: keyring::Answer,
    session: keyring::Session,
}
struct Cancellable {
    object: usize,
    unref: unsafe extern "C" fn(Object),
}
impl Cancellable {
    fn cancelled(&self, check: unsafe extern "C" fn(Object) -> c_int) -> bool {
        self.object != 0 && unsafe { check(self.object as Object) != 0 }
    }
}
impl Drop for Cancellable {
    fn drop(&mut self) {
        if self.object != 0 {
            unsafe {
                (self.unref)(self.object as Object);
            }
        }
    }
}

unsafe extern "C" fn destroy_state(data: Object) {
    drop(unsafe { Box::from_raw(data as *mut Arc<State>) });
}
unsafe extern "C" fn destroy_reply(data: Object) {
    if !data.is_null() {
        drop(unsafe { Box::from_raw(data as *mut PendingReply) });
    }
}
fn state(prompt: Object) -> Arc<State> {
    let lib = library();
    let get = api!(
        lib,
        "g_object_get_data",
        unsafe extern "C" fn(Object, *const c_char) -> Object
    );
    let set = api!(
        lib,
        "g_object_set_data_full",
        unsafe extern "C" fn(Object, *const c_char, Object, Option<unsafe extern "C" fn(Object)>)
    );
    unsafe {
        let mut value = get(prompt, c"keyveil-state".as_ptr());
        if value.is_null() {
            value = Box::into_raw(Box::new(Arc::new(State {
                closed: Arc::new(AtomicBool::new(false)),
                value: Mutex::new(None),
            }))) as Object;
            set(
                prompt,
                c"keyveil-state".as_ptr(),
                value,
                Some(destroy_state),
            );
        }
        (&*(value as *const Arc<State>)).clone()
    }
}

type Callback = Option<unsafe extern "C" fn(Object, Object, Object)>;
#[repr(C)]
struct Interface {
    type_: usize,
    instance_type: usize,
    password: Option<unsafe extern "C" fn(Object, Object, Callback, Object)>,
    password_finish: Option<unsafe extern "C" fn(Object, Object, *mut Error) -> *const c_char>,
    confirm: Option<unsafe extern "C" fn(Object, Object, Callback, Object)>,
    confirm_finish: Option<unsafe extern "C" fn(Object, Object, *mut Error) -> c_int>,
    close: Option<unsafe extern "C" fn(Object)>,
}
#[repr(C)]
struct InterfaceInfo {
    init: unsafe extern "C" fn(Object, Object),
    finalize: Option<unsafe extern "C" fn(Object, Object)>,
    data: Object,
}
#[repr(C)]
struct TypeQuery {
    type_: usize,
    name: *const c_char,
    class_size: u32,
    instance_size: u32,
}

unsafe extern "C" fn interface_init(interface: Object, _: Object) {
    let interface = unsafe { &mut *(interface as *mut Interface) };
    interface.password = Some(password);
    interface.password_finish = Some(password_finish);
    interface.confirm = Some(confirm);
    interface.confirm_finish = Some(confirm_finish);
    interface.close = Some(close);
}

fn prompt_type(lib: &Library) -> usize {
    let parent = api!(
        lib,
        "_gcr_mock_prompt_get_type",
        unsafe extern "C" fn() -> usize
    );
    let prompt = api!(lib, "gcr_prompt_get_type", unsafe extern "C" fn() -> usize);
    let query = api!(
        lib,
        "g_type_query",
        unsafe extern "C" fn(usize, *mut TypeQuery)
    );
    let register = api!(
        lib,
        "g_type_register_static_simple",
        unsafe extern "C" fn(usize, *const c_char, u32, Object, u32, Object, c_int) -> usize
    );
    let implement = api!(
        lib,
        "g_type_add_interface_static",
        unsafe extern "C" fn(usize, usize, *const InterfaceInfo)
    );
    unsafe {
        let parent = parent();
        let mut sizes = TypeQuery {
            type_: 0,
            name: null(),
            class_size: 0,
            instance_size: 0,
        };
        query(parent, &mut sizes);
        let subclass = register(
            parent,
            c"KeyveilIsolatedPrompt".as_ptr(),
            sizes.class_size,
            null_mut(),
            sizes.instance_size,
            null_mut(),
            0,
        );
        implement(
            subclass,
            prompt(),
            &InterfaceInfo {
                init: interface_init,
                finalize: None,
                data: null_mut(),
            },
        );
        subclass
    }
}

fn public_text(prompt: Object, property: &CStr) -> String {
    let lib = library();
    let get = api!(
        lib,
        "g_object_get",
        unsafe extern "C" fn(Object, *const c_char, ...)
    );
    let free = api!(lib, "g_free", unsafe extern "C" fn(Object));
    let mut text: *mut c_char = null_mut();
    unsafe {
        get(prompt, property.as_ptr(), &mut text, null::<c_char>());
        if text.is_null() {
            return String::new();
        }
        let value = CStr::from_ptr(text).to_str().unwrap().to_owned();
        free(text.cast());
        value
    }
}

unsafe extern "C" fn password(prompt: Object, cancel: Object, callback: Callback, data: Object) {
    begin(prompt, cancel, callback, data, false);
}
unsafe extern "C" fn confirm(prompt: Object, cancel: Object, callback: Callback, data: Object) {
    begin(prompt, cancel, callback, data, true);
}
fn begin(prompt: Object, cancel: Object, callback: Callback, data: Object, confirm: bool) {
    let lib = library();
    let task_new = api!(
        lib,
        "g_task_new",
        unsafe extern "C" fn(Object, Object, Callback, Object) -> Object
    );
    let complete = api!(
        lib,
        "g_task_return_pointer",
        unsafe extern "C" fn(Object, Object, Option<unsafe extern "C" fn(Object)>)
    );
    let unref = api!(lib, "g_object_unref", unsafe extern "C" fn(Object));
    let reference = api!(lib, "g_object_ref", unsafe extern "C" fn(Object) -> Object);
    let cancelled = api!(
        lib,
        "g_cancellable_is_cancelled",
        unsafe extern "C" fn(Object) -> c_int
    );
    let password_new = api!(
        lib,
        "gcr_prompt_get_password_new",
        unsafe extern "C" fn(Object) -> c_int
    );
    let state = state(prompt);
    let new = unsafe { password_new(prompt) != 0 };
    let request = keyring::Prompt {
        kind: if confirm {
            keyring::Kind::Confirm
        } else if new {
            keyring::Kind::Create
        } else {
            keyring::Kind::Unlock
        },
        title: public_text(prompt, c"title"),
        message: public_text(prompt, c"message"),
        description: public_text(prompt, c"description"),
        warning: public_text(prompt, c"warning"),
        continue_label: public_text(prompt, c"continue-label"),
        cancel_label: public_text(prompt, c"cancel-label"),
    };
    let task = unsafe { task_new(prompt, cancel, callback, data) } as usize;
    let cancel = Cancellable {
        object: if cancel.is_null() {
            0
        } else {
            unsafe { reference(cancel) as usize }
        },
        unref,
    };
    let case = std::env::var("KEYVEIL_KEYRING_UI_CASE").unwrap();
    let worker = std::thread::spawn(move || {
        let closed = state.closed.clone();
        let mut session = keyring::Session::start(RuneUi::load().unwrap(), request, move || {
            closed.load(Ordering::Acquire) || cancel.cancelled(cancelled)
        });
        let ready_deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while !session.is_ready() && std::time::Instant::now() < ready_deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !session.is_ready() {
            unsafe {
                complete(task as Object, null_mut(), Some(destroy_reply));
                unref(task as Object);
            }
            return;
        }
        println!(
            "\nFIXTURE {}",
            if case == "partial" {
                "keyring-partial"
            } else if case == "fresh" {
                "keyring-fresh"
            } else if new {
                "repeat"
            } else {
                "masked"
            }
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        loop {
            match session.poll() {
                Ok(Some(answer)) => {
                    if case == "retained" {
                        let marker =
                            std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap())
                                .join("keyring-lock-observed");
                        match std::fs::remove_file(&marker) {
                            Ok(()) => (),
                            Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                            Err(error) => panic!("lock marker reset failed: {error}"),
                        }
                        println!("\nFIXTURE keyring-lock");
                        let deadline =
                            std::time::Instant::now() + std::time::Duration::from_secs(10);
                        while !marker.exists() {
                            assert!(
                                std::time::Instant::now() < deadline,
                                "daemon lock revocation was not observed"
                            );
                            std::thread::sleep(std::time::Duration::from_millis(10));
                        }
                    }
                    // Keep the lease and its answer together. Convert to a C
                    // response only when GCR consumes it on its own context.
                    let value = Box::into_raw(Box::new(PendingReply { answer, session })) as Object;
                    unsafe {
                        complete(task as Object, value, Some(destroy_reply));
                        unref(task as Object);
                    }
                    return;
                }
                Ok(None) if std::time::Instant::now() < deadline => {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                _ => {
                    unsafe {
                        complete(task as Object, null_mut(), Some(destroy_reply));
                        unref(task as Object);
                    }
                    break;
                }
            }
        }
    });
    WORKERS.lock().unwrap().push(worker);
}

fn finish_workers() {
    // A task may complete before its producer drops the UI session and native
    // cancellable. Reap those threads before closing the prompter and exiting.
    for worker in std::mem::take(&mut *WORKERS.lock().unwrap()) {
        worker.join().unwrap();
    }
}

fn finish(prompt: Object, result: Object, error: *mut Error) -> Option<Box<PendingReply>> {
    let lib = library();
    let propagate = api!(
        lib,
        "g_task_propagate_pointer",
        unsafe extern "C" fn(Object, *mut Error) -> Object
    );
    let value = unsafe { propagate(result, error) };
    if value.is_null() {
        return None;
    }
    let reply = unsafe { Box::from_raw(value as *mut PendingReply) };
    (!state(prompt).closed.load(Ordering::Acquire)).then_some(reply)
}
unsafe extern "C" fn password_finish(
    prompt: Object,
    result: Object,
    error: *mut Error,
) -> *const c_char {
    let Some(pending) = finish(prompt, result, error) else {
        return null();
    };
    let PendingReply { answer, session } = *pending;
    let mut session = Some(session);
    let mut pointer = null();
    let delivered = answer.respond(|response| {
        let keyring::Response::Password(value) = response else {
            return false;
        };
        let reply = Box::new(Reply {
            value: Zeroizing::new(value.to_bytes_with_nul().to_vec()),
            _session: session.take().unwrap(),
        });
        pointer = reply.value.as_ptr().cast();
        *state(prompt).value.lock().unwrap() = Some(reply);
        clear_after_exchange(prompt);
        true
    });
    drop(session);
    if !delivered {
        state(prompt).value.lock().unwrap().take();
        return null();
    }
    pointer
}

unsafe extern "C" fn clear_value(data: Object) -> c_int {
    let state = unsafe { &*(data as *const Arc<State>) };
    state.value.lock().unwrap().take();
    0
}

fn clear_after_exchange(prompt: Object) {
    let lib = library();
    let idle = api!(lib, "g_idle_source_new", unsafe extern "C" fn() -> Object);
    let callback = api!(
        lib,
        "g_source_set_callback",
        unsafe extern "C" fn(
            Object,
            Option<unsafe extern "C" fn(Object) -> c_int>,
            Object,
            Option<unsafe extern "C" fn(Object)>,
        )
    );
    let context = api!(
        lib,
        "g_main_context_get_thread_default",
        unsafe extern "C" fn() -> Object
    );
    let attach = api!(
        lib,
        "g_source_attach",
        unsafe extern "C" fn(Object, Object) -> u32
    );
    let unref = api!(lib, "g_source_unref", unsafe extern "C" fn(Object));
    // GCR copies the returned text into its standard exchange synchronously
    // in on_prompt_password. Wipe our reply on the next context iteration.
    unsafe {
        let source = idle();
        callback(
            source,
            Some(clear_value),
            Box::into_raw(Box::new(state(prompt))) as Object,
            Some(destroy_state),
        );
        assert_ne!(attach(source, context()), 0);
        unref(source);
    }
}
unsafe extern "C" fn confirm_finish(prompt: Object, result: Object, error: *mut Error) -> c_int {
    let Some(pending) = finish(prompt, result, error) else {
        return 0;
    };
    let PendingReply { answer, session } = *pending;
    let mut session = Some(session);
    let confirmed = answer.respond(|response| {
        if !matches!(response, keyring::Response::Confirmed) {
            return false;
        }
        *state(prompt).value.lock().unwrap() = Some(Box::new(Reply {
            value: Zeroizing::new(Vec::new()),
            _session: session.take().unwrap(),
        }));
        clear_after_exchange(prompt);
        true
    });
    drop(session);
    if !confirmed {
        state(prompt).value.lock().unwrap().take();
    }
    confirmed as c_int
}
unsafe extern "C" fn close(prompt: Object) {
    let state = state(prompt);
    state.closed.store(true, Ordering::Release);
    state.value.lock().unwrap().take();
}

#[test]
#[ignore = "requires an isolated Sway session, isolated keyveild and KEYVEIL_GCR_LIBRARY"]
fn isolated_keyring_ui() {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").unwrap();
    assert_eq!(
        Some(runtime.clone()),
        std::env::var_os("KEYVEIL_ISOLATED_RUNTIME")
    );
    assert!(std::path::Path::new(&runtime).starts_with("/tmp"));
    if std::env::var_os("KEYVEIL_KEYRING_UI_CASE").is_none() {
        for case in ["unlock", "create", "partial", "retained", "fresh"] {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "real_gcr::ui::isolated_keyring_ui",
                    "--ignored",
                    "--nocapture",
                    "--test-threads=1",
                ])
                .env("KEYVEIL_KEYRING_UI_CASE", case)
                .stdout(Stdio::piped())
                .spawn()
                .unwrap();
            let mut completed = false;
            let mut stage = String::from("start");
            for line in BufReader::new(child.stdout.take().unwrap()).lines() {
                let line = line.unwrap();
                if line.starts_with("FIXTURE ") {
                    println!("\n{line}");
                }
                if let Some(value) = line.strip_prefix("KEYVEIL_UI_STAGE:") {
                    stage = value.to_owned();
                }
                completed |= line == format!("KEYVEIL_UI_COMPLETED:{case}");
            }
            let status = child.wait().unwrap();
            assert!(
                status.success() && completed,
                "failed {case} ({status}, completed={completed}, stage={stage})"
            );
        }
        return;
    }
    let bus = PrivateBus::start();
    unsafe {
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", bus.address.trim());
    }
    keyveil_credentials::memory::protect().unwrap();
    let lib = Library::open();
    LIBRARY.set(lib.0 as usize).unwrap();
    let service = independent::Prompter::with_prompt_type(&lib, prompt_type(&lib));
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
    let new = api!(
        lib,
        "gcr_prompt_set_password_new",
        unsafe extern "C" fn(Object, c_int)
    );
    let close = api!(
        lib,
        "gcr_system_prompt_close",
        unsafe extern "C" fn(Object, Object, *mut Error) -> c_int
    );
    let unref = api!(lib, "g_object_unref", unsafe extern "C" fn(Object));
    let destination = CString::new(service.destination.as_str()).unwrap();
    let case = std::env::var("KEYVEIL_KEYRING_UI_CASE").unwrap();
    let mut error = null_mut();
    unsafe {
        let prompt = open(destination.as_ptr(), 2, null_mut(), &mut error);
        assert!(error.is_null());
        assert!(!prompt.is_null());
        new(prompt, (case == "create") as c_int);
        let result = password(prompt, null_mut(), &mut error);
        println!("\nKEYVEIL_UI_STAGE:input-completed");
        finish_workers();
        println!("\nKEYVEIL_UI_STAGE:workers-joined");
        assert!(error.is_null());
        if matches!(case.as_str(), "partial" | "retained") {
            assert!(result.is_null(), "revoked input escaped into GCR");
        } else {
            assert!(!result.is_null());
            assert_eq!(
                CStr::from_ptr(result),
                if case == "fresh" { c"b" } else { c"a" }
            );
        }
        assert_ne!(close(prompt, null_mut(), &mut error), 0);
        assert!(error.is_null());
        println!("\nKEYVEIL_UI_STAGE:client-closed");
        unref(prompt);
        println!("\nKEYVEIL_UI_STAGE:client-released");
    }
    drop(service);
    println!("\nKEYVEIL_UI_STAGE:service-closed");
    println!("\nKEYVEIL_UI_COMPLETED:{case}");
}
