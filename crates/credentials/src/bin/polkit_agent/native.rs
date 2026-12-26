//! The native library owns PAM and the privileged authentication helper.
use keyveil_credentials::display::{
    RuneUi,
    polkit::{Conversation as Panel, Step},
};
use std::cell::RefCell;
use std::{
    ffi::{CStr, c_char, c_void},
    os::unix::net::UnixStream,
    sync::Arc,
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
    uid: u32,
    complete: std::cell::Cell<bool>,
    authorized: std::cell::Cell<bool>,
    panel: RefCell<Panel>,
}
unsafe fn update(state: &Conversation, text: *const c_char, step: Step) {
    // SAFETY: Polkit owns a valid NUL-terminated string for this callback.
    let text = unsafe { CStr::from_ptr(text) }
        .to_string_lossy()
        .into_owned();
    state
        .panel
        .borrow_mut()
        .update(step, format!("UID {}\n{text}", state.uid));
}
unsafe extern "C" fn request(_: Ptr, prompt: *const c_char, echo: i32, data: &Conversation) {
    // SAFETY: g_signal_connect_data passes the live Conversation and prompt.
    unsafe { update(data, prompt, Step::Input(echo != 0)) };
}
unsafe extern "C" fn notice<const INFO: bool>(_: Ptr, text: *const c_char, data: &Conversation) {
    // SAFETY: g_signal_connect_data passes the live Conversation and text.
    unsafe { update(data, text, if INFO { Step::Info } else { Step::Error }) };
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
fn select_user(users: &[u32], panel: &mut Panel, socket: &UnixStream) -> Option<u32> {
    match users {
        [] => return None,
        [uid] => return Some(*uid),
        _ => (),
    }
    let prompt = if keyveil_core::japanese() {
        format!("認証する UID を {users:?} から入力")
    } else {
        format!("Select authentication UID from {users:?}")
    };
    panel.update(Step::Input(true), prompt);
    while !super::channel::cancelled(socket) {
        if let Some(answer) = panel.poll().ok()? {
            let mut selected = None;
            answer.respond(|answer| {
                selected = answer
                    .to_str()
                    .ok()
                    .and_then(|text| text.parse().ok())
                    .filter(|uid| users.contains(uid));
                selected.is_some()
            });
            return selected;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

pub fn authenticate(
    users: &[u32],
    cookie: zeroize::Zeroizing<String>,
    context: String,
    socket: Arc<UnixStream>,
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
        let default_context = symbol!(
            glib,
            c"g_main_context_default",
            unsafe extern "C" fn() -> Ptr
        );
        let iteration = symbol!(
            glib,
            c"g_main_context_iteration",
            unsafe extern "C" fn(Ptr, i32) -> i32
        );
        let ui = RuneUi::load().map_err(|_| "Polkit UI unavailable")?;
        let channel = socket.clone();
        let mut panel = Panel::start(ui, context, move || super::channel::cancelled(&channel));
        let uid = select_user(users, &mut panel, &socket).ok_or("Authentication cancelled")?;
        let stopped = || super::channel::cancelled(&socket);
        if stopped() {
            return Err("Authentication cancelled".into());
        }
        // Each child owns exactly one session, including sources attached
        // by libpolkit to GLib's process-default context.
        let ctx = default_context();
        let id = identity(uid);
        if id.is_null() {
            return Err("Unsupported Unix identity".into());
        }
        // The session constructor copies the cookie into a GObject property.
        let session = keyveil_credentials::memory::with_polkit_value(&cookie, |copy| {
            create(id, copy.as_ptr())
        });
        drop(cookie);
        unref(id);
        let session = session.ok_or("Invalid authentication cookie")?;
        if session.is_null() {
            return Err("Polkit session unavailable".into());
        }
        let state = Box::new(Conversation {
            uid,
            panel: RefCell::new(panel),
            complete: std::cell::Cell::new(false),
            authorized: std::cell::Cell::new(false),
        });
        // C retains the address as opaque user data. Callbacks borrow it as
        // shared references and mutate only Cell/RefCell on this thread.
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
        let mut aborted = stopped();
        if !aborted {
            initiate(session);
        }
        while !aborted && !state.complete.get() {
            if stopped() {
                aborted = true;
                cancel(session);
                break;
            }
            iteration(ctx, 0);
            if state.complete.get() {
                break;
            }
            let answer = state.panel.borrow_mut().poll();
            match answer {
                Ok(Some(answer)) => {
                    let sent = answer.respond(|value| {
                        if stopped() {
                            return false;
                        }
                        response(session, value.as_ptr());
                        true
                    });
                    if !sent {
                        aborted = true;
                        cancel(session);
                        break;
                    }
                }
                Err(_) => {
                    aborted = true;
                    cancel(session);
                    break;
                }
                Ok(None) => (),
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        // Other references may keep the session alive after unref. Disconnect
        // every signal while state is still live, including cancelled sessions.
        for handler in handlers {
            disconnect(session, handler);
        }
        unref(session);
        if aborted
            || !state.complete.get()
            || !state.panel.borrow().finish(state.authorized.get(), stopped)
        {
            return Err("Authentication denied or cancelled".into());
        }
    }
    Ok(())
}
