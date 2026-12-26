//! GCR results must match the click sent by the isolated compositor fixture.
use super::*;

pub(super) fn exercise(lib: &Library, root: &Path) {
    let open = api!(
        lib,
        c"gcr_system_prompt_open",
        unsafe extern "C" fn(c_int, Object, *mut Object) -> Object
    );
    let confirm = api!(
        lib,
        c"gcr_prompt_confirm_run",
        unsafe extern "C" fn(Object, Object, *mut Object) -> c_int
    );
    let close = api!(
        lib,
        c"gcr_system_prompt_close",
        unsafe extern "C" fn(Object, Object, *mut Object) -> c_int
    );
    let unref = api!(lib, c"g_object_unref", unsafe extern "C" fn(Object));
    let new = api!(lib, c"g_cancellable_new", unsafe extern "C" fn() -> Object);
    let cancel = api!(lib, c"g_cancellable_cancel", unsafe extern "C" fn(Object));
    for (case, allow) in [("allow", true), ("deny", false), ("after-disconnect", true)] {
        assert!(wait_state(root, "idle", Duration::from_secs(5)));
        if case == "after-disconnect" {
            let mut child = Process(
                Command::new(std::env::current_exe().unwrap())
                    .args([
                        "--ignored",
                        "--exact",
                        "product_disappearing_client_child",
                        "--nocapture",
                    ])
                    .env("KEYVEIL_DISAPPEARING_CHILD", "1")
                    .stdout(Stdio::null())
                    .spawn()
                    .unwrap(),
            );
            assert!(wait_state(root, "active", Duration::from_secs(10)));
            thread::sleep(Duration::from_millis(700));
            child.0.kill().unwrap();
            child.0.wait().unwrap();
            assert!(
                wait_state(root, "idle", Duration::from_secs(5)),
                "caller disappearance retained its display lease"
            );
        }
        let mut error = null_mut();
        let prompt = unsafe { open(3, null_mut(), &mut error) };
        assert!(!prompt.is_null() && error.is_null());
        let request = unsafe { new() };
        let request_pointer = request as usize;
        let runtime = root.to_owned();
        let (done, finished) = std::sync::mpsc::channel();
        let driver = thread::spawn(move || {
            assert!(wait_state(&runtime, "active", Duration::from_secs(10)));
            thread::sleep(Duration::from_millis(900));
            let action = if allow { "allow" } else { "deny" };
            println!("\nFIXTURE keyring-{action}");
            std::io::stdout().flush().unwrap();
            if finished.recv_timeout(Duration::from_secs(3)).is_err() {
                unsafe {
                    cancel(request_pointer as Object);
                }
            }
        });
        let answer = unsafe { confirm(prompt, request, &mut error) };
        let _ = done.send(());
        driver.join().unwrap();
        assert!(error.is_null(), "confirmation was not answered by a click");
        assert_eq!(answer != 0, allow);
        unsafe {
            assert_ne!(close(prompt, null_mut(), &mut error), 0);
            assert!(error.is_null());
            unref(request);
            unref(prompt);
        }
        println!("\nKEYVEIL_CONFIRM_COMPLETED:{case}");
    }
}

pub(super) fn disappearing_client() {
    assert_eq!(
        std::env::var("KEYVEIL_DISAPPEARING_CHILD").as_deref(),
        Ok("1")
    );
    let root = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap());
    assert!(root.starts_with("/tmp"));
    assert_eq!(
        Some(root.into_os_string()),
        std::env::var_os("KEYVEIL_ISOLATED_RUNTIME")
    );
    let lib = Library::load();
    let open = api!(
        lib,
        c"gcr_system_prompt_open",
        unsafe extern "C" fn(c_int, Object, *mut Object) -> Object
    );
    let password = api!(
        lib,
        c"gcr_prompt_password_run",
        unsafe extern "C" fn(Object, Object, *mut Object) -> *const c_char
    );
    let mut error = null_mut();
    let prompt = unsafe { open(3, null_mut(), &mut error) };
    assert!(!prompt.is_null() && error.is_null());
    unsafe {
        password(prompt, null_mut(), &mut error);
    }
    panic!("disposable client unexpectedly returned before being terminated");
}
