//! GCR4/GLib C ABI. Retain the library because registered GTypes retain callbacks.
use std::ffi::{c_char, c_void};
pub type Ptr = *mut c_void;
pub type Callback = Option<unsafe extern "C" fn(Ptr, Ptr, Ptr)>;
pub type Destroy = Option<unsafe extern "C" fn(Ptr)>;
#[repr(C)]
pub struct Value {
    pub type_: usize,
    pub data: [u64; 2],
}
#[repr(C)]
pub struct Query {
    pub type_: usize,
    pub name: *const c_char,
    pub class_size: u32,
    pub instance_size: u32,
}
#[repr(C)]
pub struct InterfaceInfo {
    pub init: unsafe extern "C" fn(Ptr, Ptr),
    pub finalize: Ptr,
    pub data: Ptr,
}
#[repr(C)]
pub struct Interface {
    pub type_: usize,
    pub instance_type: usize,
    pub password: Option<unsafe extern "C" fn(Ptr, Ptr, Callback, Ptr)>,
    pub password_finish: Option<unsafe extern "C" fn(Ptr, Ptr, *mut Ptr) -> *const c_char>,
    pub confirm: Option<unsafe extern "C" fn(Ptr, Ptr, Callback, Ptr)>,
    pub confirm_finish: Option<unsafe extern "C" fn(Ptr, Ptr, *mut Ptr) -> i32>,
    pub close: Option<unsafe extern "C" fn(Ptr)>,
}
// Only the public prefix needed for property access is represented.
#[repr(C)]
pub struct Class {
    pub type_: usize,
    pub construct_properties: Ptr,
    pub constructor: Ptr,
    pub set: Option<unsafe extern "C" fn(Ptr, u32, *const Value, Ptr)>,
    pub get: Option<unsafe extern "C" fn(Ptr, u32, *mut Value, Ptr)>,
}
macro_rules! functions {
    ($($(#[$meta:meta])* $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)?;)+) => {
        pub struct Api { $($(#[$meta])* pub $name: unsafe extern "C" fn($($ty),*) $(-> $ret)?,)+ }
        impl Api {
            pub fn load() -> Result<Self, String> {
                // SAFETY: constant library name; retained for process lifetime.
                let library = unsafe { libc::dlopen(c"libgcr-4.so.4".as_ptr(), libc::RTLD_NOW | libc::RTLD_GLOBAL) };
                if library.is_null() { return Err("GCR4 runtime unavailable".into()); }
                Ok(Self { $($(#[$meta])* $name: {
                    let name = concat!(stringify!($name), "\0").as_bytes();
                    // SAFETY: symbols match the declared upstream C signatures.
                    let ptr = unsafe { libc::dlsym(library, name.as_ptr().cast()) };
                    if ptr.is_null() { return Err(format!("GCR4 API unavailable: {}", stringify!($name))); }
                    unsafe { std::mem::transmute::<Ptr, unsafe extern "C" fn($($ty),*) $(-> $ret)?>(ptr) }
                },)+ })
            }
        }
    }
}
functions! {
    g_object_get_type() -> usize;
    #[cfg(test)]
    g_object_new_with_properties(type_: usize, count: u32, names: *const *const c_char, values: *const Value) -> Ptr;
    #[cfg(test)]
    gcr_prompt_get_password_strength(prompt: Ptr) -> i32;
    #[cfg(test)]
    g_signal_connect_data(instance: Ptr, signal: *const c_char, handler: Ptr, data: Ptr, destroy: Ptr, flags: u32) -> libc::c_ulong;
    g_object_unref(object: Ptr);
    g_object_notify(object: Ptr, name: *const c_char);
    g_object_get_data(object: Ptr, key: *const c_char) -> Ptr;
    g_object_set_data_full(object: Ptr, key: *const c_char, data: Ptr, destroy: Destroy);
    g_object_class_override_property(class: Ptr, id: u32, name: *const c_char);
    g_value_init(value: *mut Value, type_: usize) -> *mut Value;
    g_value_copy(source: *const Value, destination: *mut Value);
    g_value_unset(value: *mut Value);
    g_value_get_string(value: *const Value) -> *const c_char;
    g_value_get_boolean(value: *const Value) -> i32;
    g_value_set_int(value: *mut Value, value_: i32);
    g_param_value_set_default(spec: Ptr, value: *mut Value);
    g_type_query(type_: usize, query: *mut Query);
    g_type_register_static_simple(parent: usize, name: *const c_char, class_size: u32, class_init: Option<unsafe extern "C" fn(Ptr, Ptr)>, instance_size: u32, instance_init: Ptr, flags: u32) -> usize;
    g_type_add_interface_static(type_: usize, interface: usize, info: *const InterfaceInfo);
    gcr_prompt_get_type() -> usize;
    gcr_system_prompter_new(mode: i32, prompt: usize) -> Ptr;
    gcr_system_prompter_register(prompter: Ptr, connection: Ptr);
    gcr_system_prompter_unregister(prompter: Ptr, wait: i32);
    g_bus_get_sync(kind: i32, cancel: Ptr, error: *mut Ptr) -> Ptr;
    g_dbus_connection_is_closed(connection: Ptr) -> i32;
    g_dbus_connection_set_exit_on_close(connection: Ptr, exit: i32);
    g_dbus_connection_call_sync(connection: Ptr, destination: *const c_char, path: *const c_char, interface: *const c_char, method: *const c_char, parameters: Ptr, reply_type: Ptr, flags: i32, timeout: i32, cancel: Ptr, error: *mut Ptr) -> Ptr;
    g_variant_parse(type_: Ptr, text: *const c_char, limit: *const c_char, end: Ptr, error: *mut Ptr) -> Ptr;
    g_variant_get_child_value(value: Ptr, index: usize) -> Ptr;
    g_variant_get_uint32(value: Ptr) -> u32;
    g_variant_unref(value: Ptr);
    g_error_free(error: Ptr);
    g_task_new(source: Ptr, cancel: Ptr, callback: Callback, data: Ptr) -> Ptr;
    g_task_get_cancellable(task: Ptr) -> Ptr;
    g_task_return_pointer(task: Ptr, value: Ptr, destroy: Destroy);
    g_task_propagate_pointer(task: Ptr, error: *mut Ptr) -> Ptr;
    g_cancellable_is_cancelled(cancel: Ptr) -> i32;
    g_main_context_iteration(context: Ptr, block: i32) -> i32;
    g_idle_add_full(priority: i32, callback: Option<unsafe extern "C" fn(Ptr) -> i32>, data: Ptr, destroy: Destroy) -> u32;
}
