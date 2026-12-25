//! The native library owns PAM and the privileged authentication helper.
use keyveil_credentials::display::RuneUi;
use std::{
    ffi::{CStr, CString, c_char, c_void},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
type Ptr = *mut c_void;
struct Library(Ptr);
impl Library {
    fn open(name: &CStr) -> Result<Self, String> {
        static LIBRARIES: std::sync::OnceLock<
            std::sync::Mutex<std::collections::HashMap<Vec<u8>, usize>>,
        > = std::sync::OnceLock::new();
        let mut libraries = LIBRARIES
            .get_or_init(Default::default)
            .lock()
            .map_err(|_| "Polkit library state unavailable")?;
        if let Some(handle) = libraries.get(name.to_bytes()) {
            return Ok(Self(*handle as Ptr));
        }
        // SAFETY: name is NUL terminated. Loaded libraries are retained for
        // process lifetime because GType registrations keep their callbacks.
        let value = unsafe { libc::dlopen(name.as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
        if !value.is_null() {
            libraries.insert(name.to_bytes().to_vec(), value as usize);
        }
        if value.is_null() {
            Err("Polkit runtime library unavailable".into())
        } else {
            Ok(Self(value))
        }
    }
    fn symbol(&self, name: &CStr) -> Result<Ptr, String> {
        // SAFETY: the library is retained and name is NUL terminated. The
        // returned address is only converted to a function by authenticate.
        let ptr = unsafe { libc::dlsym(self.0, name.as_ptr()) };
        if ptr.is_null() {
            return Err("Polkit runtime API unavailable".into());
        }
        Ok(ptr)
    }
}
// GType registrations retain function pointers for the process lifetime.
struct Conversation {
    response: unsafe extern "C" fn(Ptr, *const c_char),
    cancel: unsafe extern "C" fn(Ptr),
    stopped: Arc<AtomicBool>,
    complete: std::cell::Cell<bool>,
    authorized: std::cell::Cell<bool>,
    ui: RuneUi,
    context: String,
}
unsafe extern "C" fn request(
    session: Ptr,
    prompt: *const c_char,
    _echo: i32,
    state: &Conversation,
) {
    if state.stopped.load(Ordering::Acquire) {
        // SAFETY: Polkit passes the live session to this signal handler.
        unsafe { (state.cancel)(session) };
        return;
    }
    // SAFETY: Polkit owns the NUL-terminated prompt for this callback.
    let prompt = unsafe { CStr::from_ptr(prompt) }.to_string_lossy();
    let stopped = state.stopped.clone();
    let answer = state.ui.agent_input(
        "Polkit",
        &format!("{}\n{}", state.context, prompt),
        move || stopped.load(Ordering::Acquire),
    );
    let sent = answer.is_some_and(|answer| {
        answer.expose_secret(|value| {
            if state.stopped.load(Ordering::Acquire) || value.contains(['\n', '\r', '\0']) {
                return false;
            }
            let mut bytes = zeroize::Zeroizing::new(Vec::with_capacity(value.len() + 1));
            bytes.extend_from_slice(value.as_bytes());
            bytes.push(0);
            // SAFETY: the live session consumes the NUL-terminated response
            // synchronously, before the temporary buffer is wiped.
            unsafe { (state.response)(session, bytes.as_ptr().cast()) };
            true
        })
    });
    if !sent {
        // SAFETY: the session is live for the duration of this request.
        unsafe { (state.cancel)(session) };
    } else if !state.stopped.load(Ordering::Acquire) {
        state.ui.response_sent();
    }
}
unsafe extern "C" fn notice<const ACKNOWLEDGE: bool>(
    session: Ptr,
    text: *const c_char,
    state: &Conversation,
) {
    // SAFETY: Polkit owns the NUL-terminated message for this callback.
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    let stopped = state.stopped.clone();
    let accepted = state.ui.agent_confirm(
        "Polkit",
        &format!("{}\n{}", state.context, text),
        move || stopped.load(Ordering::Acquire),
    );
    if !accepted || state.stopped.load(Ordering::Acquire) {
        // SAFETY: Polkit passes the live session to this signal handler.
        unsafe { (state.cancel)(session) };
    } else if ACKNOWLEDGE {
        state.ui.response_sent();
    }
}
extern "C" fn completed(_session: Ptr, authorized: i32, data: &Conversation) {
    // The callback registration borrows Conversation on this GLib context.
    data.authorized.set(authorized != 0);
    data.complete.set(true);
}
pub fn prepare() -> Result<(), String> {
    Library::open(c"libgobject-2.0.so.0")?;
    Library::open(c"libglib-2.0.so.0")?;
    Library::open(c"libpolkit-gobject-1.so.0")?;
    Library::open(c"libpolkit-agent-1.so.0")?;
    Ok(())
}
pub fn authenticate(
    uid: u32,
    cookie: &str,
    context: String,
    stopped: Arc<AtomicBool>,
) -> Result<(), String> {
    let gobject = Library::open(c"libgobject-2.0.so.0")?;
    let glib = Library::open(c"libglib-2.0.so.0")?;
    let polkit = Library::open(c"libpolkit-gobject-1.so.0")?;
    let agent = Library::open(c"libpolkit-agent-1.so.0")?;
    macro_rules! symbol {
        ($library:ident, $name:literal, $signature:ty) => {
            std::mem::transmute::<Ptr, $signature>($library.symbol($name)?)
        };
    }
    // SAFETY: symbol signatures match the Polkit/GLib C APIs. Libraries remain
    // loaded, all handlers are disconnected before callback data is dropped,
    // and callbacks run on this thread. C strings live throughout each call.
    unsafe {
        let identity = symbol!(
            polkit,
            c"polkit_unix_user_new",
            unsafe extern "C" fn(u32) -> Ptr
        );
        let create = symbol!(
            agent,
            c"polkit_agent_session_new",
            unsafe extern "C" fn(Ptr, *const c_char) -> Ptr
        );
        let initiate = symbol!(
            agent,
            c"polkit_agent_session_initiate",
            unsafe extern "C" fn(Ptr)
        );
        let cancel = symbol!(
            agent,
            c"polkit_agent_session_cancel",
            unsafe extern "C" fn(Ptr)
        );
        let response = symbol!(
            agent,
            c"polkit_agent_session_response",
            unsafe extern "C" fn(Ptr, *const c_char)
        );
        let unref = symbol!(gobject, c"g_object_unref", unsafe extern "C" fn(Ptr));
        let connect = symbol!(
            gobject,
            c"g_signal_connect_data",
            unsafe extern "C" fn(Ptr, *const c_char, Ptr, Ptr, Ptr, u32) -> libc::c_ulong
        );
        let disconnect = symbol!(
            gobject,
            c"g_signal_handler_disconnect",
            unsafe extern "C" fn(Ptr, libc::c_ulong)
        );
        let context_new = symbol!(glib, c"g_main_context_new", unsafe extern "C" fn() -> Ptr);
        let push = symbol!(
            glib,
            c"g_main_context_push_thread_default",
            unsafe extern "C" fn(Ptr)
        );
        let pop = symbol!(
            glib,
            c"g_main_context_pop_thread_default",
            unsafe extern "C" fn(Ptr)
        );
        let context_unref = symbol!(glib, c"g_main_context_unref", unsafe extern "C" fn(Ptr));
        let iteration = symbol!(
            glib,
            c"g_main_context_iteration",
            unsafe extern "C" fn(Ptr, i32) -> i32
        );
        let ui = RuneUi::load().map_err(|_| "Polkit UI unavailable")?;
        let cookie = CString::new(cookie).map_err(|_| "Invalid authentication cookie")?;
        let ctx = context_new();
        push(ctx);
        let id = identity(uid);
        if id.is_null() {
            pop(ctx);
            context_unref(ctx);
            return Err("Unsupported Unix identity".into());
        }
        let session = create(id, cookie.as_ptr());
        unref(id);
        if session.is_null() {
            pop(ctx);
            context_unref(ctx);
            return Err("Polkit session unavailable".into());
        }
        let state = Box::new(Conversation {
            response,
            cancel,
            stopped,
            complete: std::cell::Cell::new(false),
            authorized: std::cell::Cell::new(false),
            ui,
            context,
        });
        // The handlers borrow the same state and mutate only Cell on this thread.
        let data = (&*state as *const Conversation).cast_mut().cast();
        let handlers = [
            connect(
                session,
                c"request".as_ptr(),
                request as *const () as Ptr,
                data,
                std::ptr::null_mut(),
                0,
            ),
            connect(
                session,
                c"show-info".as_ptr(),
                notice::<true> as *const () as Ptr,
                data,
                std::ptr::null_mut(),
                0,
            ),
            connect(
                session,
                c"show-error".as_ptr(),
                notice::<false> as *const () as Ptr,
                data,
                std::ptr::null_mut(),
                0,
            ),
            connect(
                session,
                c"completed".as_ptr(),
                completed as *const () as Ptr,
                data,
                std::ptr::null_mut(),
                0,
            ),
        ];
        initiate(session);
        while !state.complete.get() {
            if state.stopped.load(Ordering::Acquire) {
                cancel(session);
                break;
            }
            iteration(ctx, 0);
            std::thread::sleep(Duration::from_millis(10));
        }
        // Other references may keep the session alive after unref. Disconnect
        // every signal while state is still live, including cancelled sessions.
        for handler in handlers {
            disconnect(session, handler);
        }
        unref(session);
        pop(ctx);
        context_unref(ctx);
        if !state.authorized.get() {
            return Err("Authentication denied or cancelled".into());
        }
    }
    Ok(())
}
