//! Exercise the daemon's real Polkit check from two units with the same UID.
use std::{
    ffi::{c_long, c_ulong, c_void},
    io::ErrorKind,
    os::unix::net::UnixStream,
    ptr,
};

#[link(name = "pcsclite")]
unsafe extern "C" {
    fn SCardEstablishContext(
        scope: c_ulong,
        reserved1: *const c_void,
        reserved2: *const c_void,
        context: *mut c_long,
    ) -> c_long;
    fn SCardReleaseContext(context: c_long) -> c_long;
}

fn main() {
    const SCARD_SCOPE_SYSTEM: c_ulong = 2;
    const SCARD_W_SECURITY_VIOLATION: c_long = 0x8010_006a;
    assert_eq!(
        std::fs::read_to_string("/etc/keyveil-microvm-test").unwrap(),
        "keyveil-test-v1\n"
    );
    let mut context = 0;
    // The two reserved pointers must be null. No reader or card is required.
    let status = unsafe {
        SCardEstablishContext(SCARD_SCOPE_SYSTEM, ptr::null(), ptr::null(), &mut context)
    };
    match std::env::args().nth(1).as_deref() {
        Some("agent") => {
            assert_eq!(status, 0);
            assert_eq!(unsafe { SCardReleaseContext(context) }, 0);
            println!("GPG_PCSC_AGENT");
        }
        Some("other") => {
            assert_eq!(status, SCARD_W_SECURITY_VIOLATION);
            assert_eq!(
                UnixStream::connect("/run/keyveil-gpg-pcsc.sock")
                    .unwrap_err()
                    .kind(),
                ErrorKind::PermissionDenied
            );
            println!("GPG_PCSC_DENIED");
        }
        _ => panic!("expected agent or other"),
    }
}
