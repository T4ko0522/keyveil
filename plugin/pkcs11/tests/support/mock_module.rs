//! A single empty token used to observe the arguments supplied to C_Login.
use std::{
    ffi::{c_char, c_void},
    os::raw::c_ulong,
    ptr,
};
type Ulong = c_ulong;

#[repr(C)]
#[derive(Clone, Copy)]
struct Version {
    major: u8,
    minor: u8,
}
#[repr(C)]
struct SlotInfo {
    description: [u8; 64],
    manufacturer: [u8; 32],
    flags: Ulong,
    hardware: Version,
    firmware: Version,
}
#[repr(C)]
struct TokenInfo {
    label: [u8; 32],
    manufacturer: [u8; 32],
    model: [u8; 16],
    serial: [u8; 16],
    flags: Ulong,
    max_sessions: Ulong,
    sessions: Ulong,
    max_rw_sessions: Ulong,
    rw_sessions: Ulong,
    max_pin: Ulong,
    min_pin: Ulong,
    total_public: Ulong,
    free_public: Ulong,
    total_private: Ulong,
    free_private: Ulong,
    hardware: Version,
    firmware: Version,
    time: [u8; 16],
}
#[repr(C)]
struct FunctionList {
    version: Version,
    functions: [usize; 68],
}

unsafe extern "C" fn init_or_finalize(_data: *mut c_void) -> Ulong {
    0
}
unsafe extern "C" fn get_info(_info: *mut c_void) -> Ulong {
    // This generic token does not identify itself as YKCS11.
    0x54 // CKR_FUNCTION_NOT_SUPPORTED
}
unsafe extern "C" fn end_session_or_search(_session: Ulong) -> Ulong {
    0
}
unsafe extern "C" fn start_search(_session: Ulong, _template: *mut c_void, _count: Ulong) -> Ulong {
    0
}
unsafe extern "C" fn slot_list(_present: u8, slots: *mut Ulong, count: *mut Ulong) -> Ulong {
    unsafe {
        *count = 1;
        if !slots.is_null() {
            *slots = 1;
        }
    }
    0
}
unsafe extern "C" fn slot_info(_slot: Ulong, info: *mut SlotInfo) -> Ulong {
    unsafe {
        *info = SlotInfo {
            description: [b' '; 64],
            manufacturer: [b' '; 32],
            flags: 1,
            hardware: Version { major: 1, minor: 0 },
            firmware: Version { major: 1, minor: 0 },
        };
    }
    0
}
unsafe extern "C" fn token_info(_slot: Ulong, info: *mut TokenInfo) -> Ulong {
    let flags = std::env::var("MOCK_TOKEN_FLAGS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    unsafe {
        *info = TokenInfo {
            label: [b' '; 32],
            manufacturer: [b' '; 32],
            model: [b' '; 16],
            serial: [b' '; 16],
            flags,
            max_sessions: 1,
            sessions: 0,
            max_rw_sessions: 1,
            rw_sessions: 0,
            max_pin: 32,
            min_pin: 1,
            total_public: 0,
            free_public: 0,
            total_private: 0,
            free_private: 0,
            hardware: Version { major: 1, minor: 0 },
            firmware: Version { major: 1, minor: 0 },
            time: [b' '; 16],
        };
    }
    0
}
unsafe extern "C" fn open_session(
    _slot: Ulong,
    _flags: Ulong,
    _app: *mut c_void,
    _notify: *mut c_void,
    session: *mut Ulong,
) -> Ulong {
    unsafe {
        *session = 1;
    }
    0
}
unsafe extern "C" fn login(_session: Ulong, role: Ulong, pin: *const u8, len: Ulong) -> Ulong {
    let data = if pin.is_null() {
        "null"
    } else if unsafe { std::slice::from_raw_parts(pin, len as usize) } == b"654321" {
        "match"
    } else {
        "other"
    };
    let path = std::env::var_os("MOCK_LOGIN_RECORD").unwrap();
    std::fs::write(path, format!("{role}:{data}")).unwrap();
    0
}
unsafe extern "C" fn find_objects(
    _session: Ulong,
    _objects: *mut Ulong,
    _max: Ulong,
    count: *mut Ulong,
) -> Ulong {
    unsafe {
        *count = 0;
    }
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn C_GetFunctionList(result: *mut *const c_void) -> Ulong {
    let mut list = Box::new(FunctionList {
        version: Version {
            major: 2,
            minor: 40,
        },
        functions: [0; 68],
    });
    list.functions[0] = init_or_finalize as *const () as usize;
    list.functions[1] = init_or_finalize as *const () as usize;
    list.functions[2] = get_info as *const () as usize;
    list.functions[3] = C_GetFunctionList as *const () as usize;
    list.functions[4] = slot_list as *const () as usize;
    list.functions[5] = slot_info as *const () as usize;
    list.functions[6] = token_info as *const () as usize;
    list.functions[12] = open_session as *const () as usize;
    list.functions[13] = end_session_or_search as *const () as usize;
    list.functions[18] = login as *const () as usize;
    list.functions[26] = start_search as *const () as usize;
    list.functions[27] = find_objects as *const () as usize;
    list.functions[28] = end_session_or_search as *const () as usize;
    unsafe {
        ptr::write(result, Box::into_raw(list).cast());
    }
    0
}

// The PIV executable loads this library only in the test process.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ykpiv_init(state: *mut *mut c_void, _verbose: i32) -> i32 {
    unsafe {
        *state = std::ptr::dangling_mut::<c_void>();
    }
    0
}
#[unsafe(no_mangle)]
pub extern "C" fn ykpiv_connect_ex(
    _state: *mut c_void,
    _reader: *const c_char,
    _secure: bool,
) -> i32 {
    0
}
#[unsafe(no_mangle)]
pub extern "C" fn ykpiv_done(_state: *mut c_void) -> i32 {
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ykpiv_get_pin_retries(_state: *mut c_void, tries: *mut i32) -> i32 {
    unsafe {
        *tries = 3;
    }
    0
}
#[unsafe(no_mangle)]
pub unsafe extern "C" fn ykpiv_verify(
    _state: *mut c_void,
    pin: *const c_char,
    _tries: *mut i32,
) -> i32 {
    let matches =
        !pin.is_null() && unsafe { std::ffi::CStr::from_ptr(pin) }.to_bytes() == b"654321";
    if let Some(path) = std::env::var_os("MOCK_LOGIN_RECORD") {
        let _ = std::fs::write(path, if matches { "match" } else { "other" });
    }
    if matches { 0 } else { -1 }
}
