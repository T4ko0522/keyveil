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
        let mut libraries = LIBRARIES.get_or_init(Default::default).lock().unwrap();
        if let Some(handle) = libraries.get(name.to_bytes()) {
            return Ok(Self(*handle as Ptr));
        }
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
    unsafe fn symbol<T: Copy>(&self, name: &CStr) -> Result<T, String> {
        let ptr = unsafe { libc::dlsym(self.0, name.as_ptr()) };
        if ptr.is_null() {
            return Err("Polkit runtime API unavailable".into());
        }
        Ok(unsafe { std::mem::transmute_copy(&ptr) })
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
unsafe extern "C" fn request(session: Ptr, prompt: *const c_char, _echo: i32, data: Ptr) {
    let state = unsafe { &*data.cast::<Conversation>() };
    if state.stopped.load(Ordering::Acquire) {
        unsafe { (state.cancel)(session) };
        return;
    }
    let prompt = unsafe { CStr::from_ptr(prompt) }.to_string_lossy();
    let stopped = state.stopped.clone();
    let answer = state.ui.agent_input(
        "Polkit",
        &format!("{}\n{}", state.context, prompt),
        move || stopped.load(Ordering::Acquire),
    );
    if let Some(answer) = answer.filter(|_| !state.stopped.load(Ordering::Acquire)) {
        let sent = answer.expose_secret(|value| {
            if value.contains(['\n', '\r', '\0']) {
                unsafe { (state.cancel)(session) };
                return false;
            }
            if let Ok(value) = CString::new(value) {
                unsafe { (state.response)(session, value.as_ptr()) };
                let mut bytes = value.into_bytes_with_nul();
                for byte in &mut bytes {
                    unsafe {
                        std::ptr::write_volatile(byte, 0);
                    }
                }
                std::sync::atomic::compiler_fence(Ordering::SeqCst);
                true
            } else {
                unsafe { (state.cancel)(session) };
                false
            }
        });
        drop(answer);
        if sent && !state.stopped.load(Ordering::Acquire) {
            state.ui.response_sent();
        }
    } else {
        unsafe { (state.cancel)(session) };
    }
}
unsafe extern "C" fn notice<const ACKNOWLEDGE: bool>(session: Ptr, text: *const c_char, data: Ptr) {
    let state = unsafe { &*data.cast::<Conversation>() };
    let text = unsafe { CStr::from_ptr(text) }.to_string_lossy();
    let stopped = state.stopped.clone();
    let accepted = state.ui.agent_confirm(
        "Polkit",
        &format!("{}\n{}", state.context, text),
        move || stopped.load(Ordering::Acquire),
    );
    if !accepted || state.stopped.load(Ordering::Acquire) {
        unsafe { (state.cancel)(session) };
    } else if ACKNOWLEDGE {
        state.ui.response_sent();
    }
}
unsafe extern "C" fn completed(_session: Ptr, authorized: i32, data: Ptr) {
    unsafe {
        (*data.cast::<Conversation>())
            .authorized
            .set(authorized != 0);
        (*data.cast::<Conversation>()).complete.set(true);
    }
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
    unsafe {
        let identity: unsafe extern "C" fn(u32) -> Ptr = polkit.symbol(c"polkit_unix_user_new")?;
        let create: unsafe extern "C" fn(Ptr, *const c_char) -> Ptr =
            agent.symbol(c"polkit_agent_session_new")?;
        let initiate: unsafe extern "C" fn(Ptr) = agent.symbol(c"polkit_agent_session_initiate")?;
        let cancel = agent.symbol(c"polkit_agent_session_cancel")?;
        let response = agent.symbol(c"polkit_agent_session_response")?;
        let unref: unsafe extern "C" fn(Ptr) = gobject.symbol(c"g_object_unref")?;
        let connect: unsafe extern "C" fn(Ptr, *const c_char, Ptr, Ptr, Ptr, u32) -> u64 =
            gobject.symbol(c"g_signal_connect_data")?;
        let context_new: unsafe extern "C" fn() -> Ptr = glib.symbol(c"g_main_context_new")?;
        let push: unsafe extern "C" fn(Ptr) = glib.symbol(c"g_main_context_push_thread_default")?;
        let pop: unsafe extern "C" fn(Ptr) = glib.symbol(c"g_main_context_pop_thread_default")?;
        let context_unref: unsafe extern "C" fn(Ptr) = glib.symbol(c"g_main_context_unref")?;
        let iteration: unsafe extern "C" fn(Ptr, i32) -> i32 =
            glib.symbol(c"g_main_context_iteration")?;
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
        let mut state = Box::new(Conversation {
            response,
            cancel,
            stopped,
            complete: std::cell::Cell::new(false),
            authorized: std::cell::Cell::new(false),
            ui,
            context,
        });
        let data = (&mut *state as *mut Conversation).cast();
        connect(
            session,
            c"request".as_ptr(),
            request as *const () as Ptr,
            data,
            std::ptr::null_mut(),
            0,
        );
        connect(
            session,
            c"show-info".as_ptr(),
            notice::<true> as *const () as Ptr,
            data,
            std::ptr::null_mut(),
            0,
        );
        connect(
            session,
            c"show-error".as_ptr(),
            notice::<false> as *const () as Ptr,
            data,
            std::ptr::null_mut(),
            0,
        );
        connect(
            session,
            c"completed".as_ptr(),
            completed as *const () as Ptr,
            data,
            std::ptr::null_mut(),
            0,
        );
        initiate(session);
        while !state.complete.get() {
            if state.stopped.load(Ordering::Acquire) {
                cancel(session);
                break;
            }
            iteration(ctx, 0);
            std::thread::sleep(Duration::from_millis(10));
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
