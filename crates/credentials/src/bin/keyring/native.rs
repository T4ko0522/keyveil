//! Implements GcrPrompt using public GObject ABI; GCR alone owns secret exchange.
#[path = "ffi.rs"]
mod ffi;
use ffi::*;
use std::{
    cell::{Cell, RefCell},
    ffi::{CStr, c_char},
    io::{Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    process::{Child, Command, Stdio},
    ptr::{null, null_mut},
    rc::{Rc, Weak},
    sync::{
        OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use zeroize::Zeroizing;
static API: OnceLock<Api> = OnceLock::new();
static STOP: AtomicBool = AtomicBool::new(false);
fn api() -> &'static Api {
    match API.get() {
        Some(api) => api,
        None => std::process::abort(),
    }
}
thread_local! { static STATES: RefCell<Vec<Weak<State>>> = const { RefCell::new(Vec::new()) }; }
const PROPERTIES: [&CStr; 11] = [
    c"title",
    c"message",
    c"description",
    c"warning",
    c"password-new",
    c"password-strength",
    c"choice-label",
    c"choice-chosen",
    c"caller-window",
    c"continue-label",
    c"cancel-label",
];
struct Stored(Value);
impl Drop for Stored {
    fn drop(&mut self) {
        unsafe {
            (api().g_value_unset)(&mut self.0);
        }
    }
}
struct Worker {
    socket: UnixStream,
    child: Child,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.socket.shutdown(Shutdown::Both);
        // Reap every exec'd UI; no request or Rune state is reused.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
struct Pending {
    task: Ptr,
    worker: Worker,
    deadline: Instant,
}
struct Reply {
    value: Zeroizing<Vec<u8>>,
    worker: Worker,
}
struct State {
    properties: RefCell<Vec<Option<Stored>>>,
    password_strength: Cell<i32>,
    pending: RefCell<Option<Pending>>,
    reply: RefCell<Option<Reply>>,
    closed: AtomicBool,
}
fn state(prompt: Ptr) -> Rc<State> {
    unsafe {
        let mut value = (api().g_object_get_data)(prompt, c"keyveil-prompt-state".as_ptr());
        if value.is_null() {
            let state = Rc::new(State {
                properties: RefCell::new((0..PROPERTIES.len()).map(|_| None).collect()),
                password_strength: Cell::new(0),
                pending: RefCell::new(None),
                reply: RefCell::new(None),
                closed: AtomicBool::new(false),
            });
            STATES.with(|states| states.borrow_mut().push(Rc::downgrade(&state)));
            value = Box::into_raw(Box::new(state)).cast();
            (api().g_object_set_data_full)(
                prompt,
                c"keyveil-prompt-state".as_ptr(),
                value,
                Some(destroy_state),
            );
        }
        (&*value.cast::<Rc<State>>()).clone()
    }
}
unsafe extern "C" fn destroy_state(data: Ptr) {
    drop(unsafe { Box::from_raw(data.cast::<Rc<State>>()) });
}
unsafe extern "C" fn set_property(prompt: Ptr, id: u32, value: *const Value, _: Ptr) {
    let state = state(prompt);
    let Some(index) = (id as usize)
        .checked_sub(1)
        .filter(|i| *i < PROPERTIES.len())
    else {
        return;
    };
    let mut copy = Value {
        type_: 0,
        data: [0; 2],
    };
    unsafe {
        (api().g_value_init)(&mut copy, (*value).type_);
        (api().g_value_copy)(value, &mut copy);
    }
    state.properties.borrow_mut()[index] = Some(Stored(copy));
}
unsafe extern "C" fn get_property(prompt: Ptr, id: u32, value: *mut Value, spec: Ptr) {
    let state = state(prompt);
    if id == 6 {
        unsafe {
            (api().g_value_set_int)(value, state.password_strength.get());
        }
        return;
    }
    let properties = state.properties.borrow();
    let Some(index) = (id as usize)
        .checked_sub(1)
        .filter(|i| *i < properties.len())
    else {
        return;
    };
    unsafe {
        if let Some(source) = &properties[index] {
            (api().g_value_copy)(&source.0, value);
        } else {
            (api().g_param_value_set_default)(spec, value);
        }
    }
}
unsafe extern "C" fn class_init(class: Ptr, _: Ptr) {
    let prefix = unsafe { &mut *class.cast::<Class>() };
    prefix.set = Some(set_property);
    prefix.get = Some(get_property);
    for (index, name) in PROPERTIES.iter().enumerate() {
        unsafe {
            (api().g_object_class_override_property)(class, index as u32 + 1, name.as_ptr());
        }
    }
}
unsafe extern "C" fn interface_init(interface: Ptr, _: Ptr) {
    let interface = unsafe { &mut *interface.cast::<Interface>() };
    interface.password = Some(password);
    interface.password_finish = Some(password_finish);
    interface.confirm = Some(confirm);
    interface.confirm_finish = Some(confirm_finish);
    interface.close = Some(close);
}
fn prompt_type() -> usize {
    unsafe {
        let parent = (api().g_object_get_type)();
        let mut query = Query {
            type_: 0,
            name: null(),
            class_size: 0,
            instance_size: 0,
        };
        (api().g_type_query)(parent, &mut query);
        let type_ = (api().g_type_register_static_simple)(
            parent,
            c"KeyveilPrompt".as_ptr(),
            query.class_size,
            Some(class_init),
            query.instance_size,
            null_mut(),
            0,
        );
        (api().g_type_add_interface_static)(
            type_,
            (api().gcr_prompt_get_type)(),
            &InterfaceInfo {
                init: interface_init,
                finalize: null_mut(),
                data: null_mut(),
            },
        );
        type_
    }
}
fn text(state: &State, index: usize) -> String {
    let props = state.properties.borrow();
    let Some(value) = &props[index] else {
        return String::new();
    };
    let ptr = unsafe { (api().g_value_get_string)(&value.0) };
    if ptr.is_null() {
        String::new()
    } else {
        unsafe { CStr::from_ptr(ptr) }
            .to_string_lossy()
            .into_owned()
    }
}
fn worker(state: &State, confirm: bool) -> Result<Worker, Box<dyn std::error::Error>> {
    // Optional choice controls require an explicit UI contract; do not silently
    // accept them with a hidden default.
    if !text(state, 6).is_empty() {
        return Err("Unsupported prompt choice".into());
    }
    let new = state.properties.borrow()[4]
        .as_ref()
        .is_some_and(|v| unsafe { (api().g_value_get_boolean)(&v.0) != 0 });
    let metadata = serde_json::to_vec(&(
        if confirm {
            2u8
        } else if new {
            1
        } else {
            0
        },
        text(state, 0),
        text(state, 1),
        text(state, 2),
        text(state, 3),
        text(state, 9),
        text(state, 10),
    ))?;
    let (socket, child) = UnixStream::pair()?;
    socket.set_write_timeout(Some(Duration::from_secs(2)))?;
    socket.set_read_timeout(Some(Duration::from_secs(2)))?;
    let child = Command::new(std::env::current_exe()?)
        .arg("--internal-ui")
        .stdin(Stdio::from(std::os::fd::OwnedFd::from(child)))
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    let worker = Worker { socket, child };
    super::ui::write_frame(&worker.socket, &metadata)?;
    Ok(worker)
}
unsafe extern "C" fn password(prompt: Ptr, cancel: Ptr, callback: Callback, data: Ptr) {
    begin(prompt, cancel, callback, data, false);
}
unsafe extern "C" fn confirm(prompt: Ptr, cancel: Ptr, callback: Callback, data: Ptr) {
    begin(prompt, cancel, callback, data, true);
}
fn begin(prompt: Ptr, cancel: Ptr, callback: Callback, data: Ptr, confirm: bool) {
    let state = state(prompt);
    let task = unsafe { (api().g_task_new)(prompt, cancel, callback, data) };
    // Never overwrite a live operation on the same prompt.
    let worker = if state.closed.load(Ordering::Acquire) || state.pending.borrow().is_some() {
        None
    } else {
        worker(&state, confirm).ok()
    };
    match worker {
        Some(worker) => {
            *state.pending.borrow_mut() = Some(Pending {
                task,
                worker,
                deadline: Instant::now() + Duration::from_secs(300),
            })
        }
        None => unsafe {
            (api().g_task_return_pointer)(task, null_mut(), None);
            (api().g_object_unref)(task);
        },
    }
}
fn task_cancelled(task: Ptr) -> bool {
    unsafe {
        let cancel = (api().g_task_get_cancellable)(task);
        !cancel.is_null() && (api().g_cancellable_is_cancelled)(cancel) != 0
    }
}
fn complete(state: &Rc<State>) {
    let mut pending = state.pending.borrow_mut();
    let Some(request) = pending.as_mut() else {
        return;
    };
    let mut fd = libc::pollfd {
        fd: std::os::fd::AsRawFd::as_raw_fd(&request.worker.socket),
        events: libc::POLLIN,
        revents: 0,
    };
    let aborted = state.closed.load(Ordering::Acquire)
        || task_cancelled(request.task)
        || Instant::now() >= request.deadline;
    let ready = unsafe { libc::poll(&mut fd, 1, 0) };
    if !aborted && ready == 0 {
        return;
    }
    let Some(request) = pending.take() else {
        return;
    };
    let mut marker = [0];
    let accepted = !aborted
        && ready > 0
        && (&request.worker.socket).read_exact(&mut marker).is_ok()
        && marker == *b"R";
    let pointer = if accepted {
        Box::into_raw(Box::new(request.worker)).cast()
    } else {
        null_mut()
    };
    unsafe {
        (api().g_task_return_pointer)(request.task, pointer, Some(destroy_worker));
        (api().g_object_unref)(request.task);
    }
}
unsafe extern "C" fn destroy_worker(data: Ptr) {
    if !data.is_null() {
        drop(unsafe { Box::from_raw(data.cast::<Worker>()) });
    }
}
fn finish(prompt: Ptr, result: Ptr, error: *mut Ptr) -> Option<Worker> {
    let value = unsafe { (api().g_task_propagate_pointer)(result, error) };
    if value.is_null() {
        return None;
    }
    let worker = unsafe { *Box::from_raw(value.cast::<Worker>()) };
    if state(prompt).closed.load(Ordering::Acquire) || task_cancelled(result) {
        return None;
    }
    Some(worker)
}
fn response(prompt: Ptr, result: Ptr, error: *mut Ptr, confirm: bool) -> *const c_char {
    let Some(worker) = finish(prompt, result, error) else {
        return null();
    };
    if (&worker.socket).write_all(b"V").is_err() {
        return null();
    }
    let Ok(value) = super::ui::read_frame(&worker.socket) else {
        return null();
    };
    let state = state(prompt);
    if state.closed.load(Ordering::Acquire) || task_cancelled(result) {
        return null();
    }
    if confirm {
        if value.as_slice() != b"\x01" {
            return null();
        }
    } else if CStr::from_bytes_with_nul(&value).is_err() {
        return null();
    }
    if !confirm {
        // GcrPrompt reserves zero for an empty password. This is a presence
        // indicator, not a password quality estimate. GNOME Keyring uses zero
        // to request approval for unencrypted storage.
        state.password_strength.set(i32::from(value.len() > 1));
        unsafe {
            (api().g_object_notify)(prompt, c"password-strength".as_ptr());
        }
    }
    let pointer = value.as_ptr().cast();
    *state.reply.borrow_mut() = Some(Reply { value, worker });
    // GCR consumes the pointer synchronously in its completion callback. The
    // idle callback wipes it and acknowledges the child only after that returns.
    unsafe {
        (api().g_idle_add_full)(
            200,
            Some(clear_reply),
            Box::into_raw(Box::new(state)).cast(),
            Some(destroy_state),
        );
    }
    pointer
}
unsafe extern "C" fn password_finish(prompt: Ptr, result: Ptr, error: *mut Ptr) -> *const c_char {
    response(prompt, result, error, false)
}
unsafe extern "C" fn confirm_finish(prompt: Ptr, result: Ptr, error: *mut Ptr) -> i32 {
    i32::from(!response(prompt, result, error, true).is_null())
}
unsafe extern "C" fn clear_reply(data: Ptr) -> i32 {
    let state = unsafe { &*data.cast::<Rc<State>>() };
    if let Some(reply) = state.reply.borrow_mut().take() {
        drop(reply.value);
        if !state.closed.load(Ordering::Acquire) {
            let _ = (&reply.worker.socket).write_all(b"A");
        }
        drop(reply.worker);
    }
    0
}
unsafe extern "C" fn close(prompt: Ptr) {
    let state = state(prompt);
    state.closed.store(true, Ordering::Release);
    state.reply.borrow_mut().take();
    complete(&state);
}
extern "C" fn stop(_: i32) {
    STOP.store(true, Ordering::Release);
}
fn bus_call(connection: Ptr, method: &CStr, parameters: &CStr) -> Result<u32, String> {
    unsafe {
        let mut error = null_mut();
        let parameters = (api().g_variant_parse)(
            null_mut(),
            parameters.as_ptr(),
            null(),
            null_mut(),
            &mut error,
        );
        if !error.is_null() {
            (api().g_error_free)(error);
            return Err("Invalid registration parameters".into());
        }
        let reply = (api().g_dbus_connection_call_sync)(
            connection,
            c"org.freedesktop.DBus".as_ptr(),
            c"/org/freedesktop/DBus".as_ptr(),
            c"org.freedesktop.DBus".as_ptr(),
            method.as_ptr(),
            parameters,
            null_mut(),
            0,
            3000,
            null_mut(),
            &mut error,
        );
        if reply.is_null() {
            if !error.is_null() {
                (api().g_error_free)(error);
            }
            return Err("Session registration failed".into());
        }
        let child = (api().g_variant_get_child_value)(reply, 0);
        let value = (api().g_variant_get_uint32)(child);
        (api().g_variant_unref)(child);
        (api().g_variant_unref)(reply);
        Ok(value)
    }
}
pub fn run() -> Result<(), String> {
    let address = std::env::var("DBUS_SESSION_BUS_ADDRESS")
        .map_err(|_| "An explicit local session bus is required")?;
    if !local_address(&address) {
        return Err("A local Unix session bus is required".into());
    }
    if ["G_MESSAGES_DEBUG", "GCR_DEBUG", "G_DBUS_DEBUG"]
        .iter()
        .any(|name| std::env::var_os(name).is_some())
    {
        return Err("GCR debugging must be disabled".into());
    }
    let loaded = Api::load()?;
    API.set(loaded).map_err(|_| "GCR already initialized")?;
    unsafe {
        libc::signal(libc::SIGTERM, stop as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, stop as *const () as libc::sighandler_t);
    }
    let mut error = null_mut();
    let connection = unsafe { (api().g_bus_get_sync)(2, null_mut(), &mut error) };
    if connection.is_null() {
        if !error.is_null() {
            unsafe {
                (api().g_error_free)(error);
            }
        }
        return Err("Session bus unavailable".into());
    }
    // Publish the object on this private connection before owning the well-known
    // name, so Type=dbus readiness never races interface registration.
    unsafe {
        (api().g_dbus_connection_set_exit_on_close)(connection, 0);
    }
    let prompter = unsafe { (api().gcr_system_prompter_new)(1, prompt_type()) };
    if prompter.is_null() {
        unsafe {
            (api().g_object_unref)(connection);
        }
        return Err("GCR prompter unavailable".into());
    }
    unsafe {
        (api().gcr_system_prompter_register)(prompter, connection);
    }
    // DO_NOT_QUEUE only: never replace, and never permit replacement.
    let registration = bus_call(
        connection,
        c"RequestName",
        c"('org.gnome.keyring.SystemPrompter', uint32 4)",
    );
    if registration != Ok(1) {
        unsafe {
            (api().gcr_system_prompter_unregister)(prompter, 0);
            (api().g_object_unref)(prompter);
            (api().g_object_unref)(connection);
        }
        return Err("Another prompter owns the session".into());
    }
    let mut disconnected = false;
    while !STOP.load(Ordering::Acquire) {
        if unsafe { (api().g_dbus_connection_is_closed)(connection) } != 0 {
            disconnected = true;
            break;
        }
        unsafe {
            (api().g_main_context_iteration)(null_mut(), 0);
        }
        STATES.with(|states| {
            states.borrow_mut().retain(|weak| {
                if let Some(state) = weak.upgrade() {
                    complete(&state);
                    true
                } else {
                    false
                }
            });
        });
        std::thread::sleep(Duration::from_millis(5));
    }
    unsafe {
        (api().gcr_system_prompter_unregister)(prompter, 0);
        (api().g_object_unref)(prompter);
    }
    STATES.with(|states| {
        for state in states.borrow().iter().filter_map(Weak::upgrade) {
            state.closed.store(true, Ordering::Release);
            state.reply.borrow_mut().take();
            complete(&state);
        }
    });
    // Drain task completions and reply destructors after all requests are revoked.
    while unsafe { (api().g_main_context_iteration)(null_mut(), 0) } != 0 {}
    let _ = bus_call(
        connection,
        c"ReleaseName",
        c"('org.gnome.keyring.SystemPrompter',)",
    );
    unsafe {
        (api().g_object_unref)(connection);
    }
    if disconnected {
        Err("Session bus disconnected".into())
    } else {
        Ok(())
    }
}

fn local_address(address: &str) -> bool {
    use zbus::address::{Address, Transport, transport::UnixSocket};
    if address.contains(';') {
        return false;
    }
    let Ok(address) = address.parse::<Address>() else {
        return false;
    };
    match address.transport() {
        Transport::Unix(unix) => match unix.path() {
            UnixSocket::File(path) => path.is_absolute(),
            #[cfg(target_os = "linux")]
            UnixSocket::Abstract(name) => !name.is_empty(),
            _ => false,
        },
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn completed_password_exports_nonzero_strength_only_for_nonempty_input() {
        use super::*;
        API.set(Api::load().unwrap()).ok().unwrap();
        let prompt_type = prompt_type();
        unsafe extern "C" fn notified(_: Ptr, _: Ptr, data: Ptr) {
            unsafe { &*data.cast::<Cell<u32>>() }.set(1);
        }
        for (fixture, expected, bytes) in [("empty", 0, c""), ("nonempty", 1, c"public-fixture")] {
            unsafe {
                let prompt = (api().g_object_new_with_properties)(prompt_type, 0, null(), null());
                assert!(!prompt.is_null());
                let changed = Cell::new(0u32);
                (api().g_signal_connect_data)(
                    prompt,
                    c"notify::password-strength".as_ptr(),
                    notified as *const () as Ptr,
                    (&changed as *const Cell<u32>).cast_mut().cast(),
                    null_mut(),
                    0,
                );
                let (socket, child_socket) = UnixStream::pair().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(3)))
                    .unwrap();
                let child = Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "native::tests::secret_reply_child", "--ignored"])
                    .env("KEYVEIL_KEYRING_RESPONSE_FIXTURE", fixture)
                    .stdin(Stdio::from(std::os::fd::OwnedFd::from(child_socket)))
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap();
                let task = (api().g_task_new)(prompt, null_mut(), None, null_mut());
                (api().g_task_return_pointer)(
                    task,
                    Box::into_raw(Box::new(Worker { socket, child })).cast(),
                    Some(destroy_worker),
                );
                let mut error = null_mut();
                let password = password_finish(prompt, task, &mut error);
                assert!(error.is_null());
                assert!(!password.is_null());
                assert_eq!(CStr::from_ptr(password), bytes);
                assert_eq!((api().gcr_prompt_get_password_strength)(prompt), expected);
                assert_eq!(
                    changed.get(),
                    1,
                    "GCR must be notified to export the property"
                );
                while (api().g_main_context_iteration)(null_mut(), 0) != 0 {}
                (api().g_object_unref)(task);
                (api().g_object_unref)(prompt);
            }
        }
    }

    #[test]
    #[ignore = "private UI boundary fixture, spawned only by the strength regression"]
    fn secret_reply_child() {
        use super::*;
        use std::os::fd::FromRawFd;
        let mut socket = unsafe { UnixStream::from_raw_fd(0) };
        let mut command = [0];
        socket.read_exact(&mut command).unwrap();
        assert_eq!(command, *b"V");
        let bytes =
            if std::env::var("KEYVEIL_KEYRING_RESPONSE_FIXTURE").as_deref() == Ok("nonempty") {
                b"public-fixture\0".as_slice()
            } else {
                b"\0"
            };
        super::super::ui::write_frame(&socket, bytes).unwrap();
        let _ = socket.read_exact(&mut command);
    }

    #[test]
    fn only_explicit_local_client_socket_addresses_are_accepted() {
        for address in [
            "unix:path=/tmp/private-bus,guid=0123456789abcdef0123456789abcdef",
            "unix:abstract=private-bus",
        ] {
            assert!(super::local_address(address), "{address}");
        }
        for address in [
            "",
            "tcp:host=127.0.0.1,port=1234",
            "unixexec:path=/bin/false",
            "autolaunch:",
            "unix:path=relative",
            "unix:dir=/tmp",
            "unix:path=/tmp/private;unixexec:path=/bin/false",
        ] {
            assert!(!super::local_address(address), "{address}");
        }
    }
}
