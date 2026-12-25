//! Private C ABI for the two clients. The UI runs in a disposable process.
use std::{
    env,
    ffi::{CStr, c_char, c_ulong, c_void},
    io::{self, Read, Write},
    net::Shutdown,
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::{Child, Command, Stdio},
    ptr,
};
use zeroize::Zeroizing;

struct Dialog {
    client: UnixStream,
    helper: Child,
}

impl Dialog {
    fn launch(args: &[&str]) -> io::Result<Self> {
        let (client, remote) = UnixStream::pair()?;
        let helper = Command::new(env::current_exe()?.with_file_name("keyveil-plugin-pkcs11"))
            .args(args)
            .stdin(OwnedFd::from(remote))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?;
        Ok(Self { client, helper })
    }

    fn pin(mut self, output: &mut [u8]) -> io::Result<bool> {
        // Include one extra byte to detect oversized or incomplete replies.
        let mut pin = Zeroizing::new(Vec::with_capacity(output.len()));
        (&self.client)
            .take(output.len() as u64)
            .read_to_end(&mut pin)?;
        if !self.helper.wait()?.success() || pin.is_empty() || pin.len() >= output.len() {
            return Ok(false);
        }
        output[..pin.len()].copy_from_slice(&pin);
        output[pin.len()] = 0;
        Ok(true)
    }

    fn finish(mut self, success: bool) {
        if success && self.client.write_all(b"S").is_ok() {
            // Keep the control channel open while the displayed completion exits.
            let _ = self.helper.wait();
        }
    }
}

impl Drop for Dialog {
    fn drop(&mut self) {
        let _ = self.client.shutdown(Shutdown::Both);
        let _ = self.helper.wait();
    }
}

fn read_pin(output: &mut [u8], args: &[&str]) -> bool {
    Dialog::launch(args)
        .and_then(|dialog| dialog.pin(output))
        .unwrap_or(false)
}

/// # Safety
/// `module` is a NUL-terminated provider path. The caller owns a writable
/// `capacity`-byte buffer and wipes it immediately after C_Login.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn keyveil_pkcs11_pin(
    output: *mut u8,
    capacity: usize,
    module: *const c_char,
    context: bool,
    flags: c_ulong,
    min: c_ulong,
    max: c_ulong,
) -> bool {
    if module.is_null() || output.is_null() {
        return false;
    }
    let Ok(module) = unsafe { CStr::from_ptr(module) }.to_str() else {
        return false;
    };
    if module.is_empty() || module.chars().any(char::is_control) {
        return false;
    }
    read_pin(
        unsafe { std::slice::from_raw_parts_mut(output, capacity) },
        &[
            module,
            &context.to_string(),
            &flags.to_string(),
            &min.to_string(),
            &max.to_string(),
        ],
    )
}

/// # Safety
/// The client owns a writable buffer of `capacity` bytes for this call and
/// wipes it immediately after PIN verification.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn keyveil_piv_pin(output: *mut u8, capacity: usize, remaining: i32) -> bool {
    !output.is_null()
        && read_pin(
            unsafe { std::slice::from_raw_parts_mut(output, capacity) },
            &[&remaining.to_string()],
        )
}

#[unsafe(no_mangle)]
pub extern "C" fn keyveil_touch_start(policy: u8) -> *mut c_void {
    // YKPIV_TOUCHPOLICY_ALWAYS / CACHED, also used by YKCS11.
    let policy = match policy {
        2 => "always",
        3 => "cached",
        _ => return ptr::null_mut(),
    };
    Dialog::launch(&["touch", policy]).map_or(ptr::null_mut(), |notice| {
        Box::into_raw(Box::new(notice)).cast()
    })
}

/// # Safety
/// The client passes the result of keyveil_touch_start exactly once and
/// reports whether the corresponding card operation returned successfully.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn keyveil_touch_stop(notice: *mut c_void, success: bool) {
    if !notice.is_null() {
        unsafe { Box::from_raw(notice.cast::<Dialog>()) }.finish(success);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn touch_completion_is_sent_only_for_a_successful_card_operation() {
        for success in [false, true] {
            let (client, mut receiver) = UnixStream::pair().unwrap();
            receiver
                .set_read_timeout(Some(Duration::from_secs(2)))
                .unwrap();
            let helper = Command::new(env::current_exe().unwrap())
                .arg("--list")
                .stdout(Stdio::null())
                .spawn()
                .unwrap();
            let notice = Box::into_raw(Box::new(Dialog { client, helper })).cast();
            unsafe { keyveil_touch_stop(notice, success) };
            let mut bytes = Vec::new();
            receiver.read_to_end(&mut bytes).unwrap();
            assert_eq!(
                bytes.as_slice(),
                if success { b"S".as_slice() } else { b"" }
            );
        }
        unsafe { keyveil_touch_stop(ptr::null_mut(), true) };
    }
}
