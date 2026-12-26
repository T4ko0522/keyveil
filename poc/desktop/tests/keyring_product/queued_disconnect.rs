//! An already queued product request must survive the visible caller's exit.
use super::*;
use std::fs;

struct CancelOnExit {
    request: usize,
    cancel: unsafe extern "C" fn(Object),
}

impl Drop for CancelOnExit {
    fn drop(&mut self) {
        unsafe { (self.cancel)(self.request as Object) };
    }
}

fn wait_queue(root: &Path, queued: usize) -> bool {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let mut socket = UnixStream::connect(root.join("keyveil/daemon.sock")).unwrap();
        socket
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        socket
            .write_all(b"{\"Status\":{\"watch\":false}}\n")
            .unwrap();
        let mut line = String::new();
        BufReader::new(socket).read_line(&mut line).unwrap();
        if line.contains("\"state\":\"active\"") && line.contains(&format!("\"queued\":{queued},"))
        {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn wait_visible_panel() {
    // Read only HEADLESS-1 on the absolute disposable Wayland socket checked
    // by run_product. The red close control is the same readiness criterion as
    // the compositor fixture, independent of display-lease acquisition.
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let frame = Command::new("grim")
            .args(["-o", "HEADLESS-1", "-t", "ppm", "-"])
            .output()
            .unwrap();
        assert!(frame.status.success());
        let pixels = frame.stdout.splitn(4, |c| *c == b'\n').nth(3).unwrap();
        assert_eq!(pixels.len(), 1280 * 720 * 3);
        if pixels
            .as_chunks::<3>()
            .0
            .iter()
            .take(1280 * 60)
            .any(|rgb| rgb[0] > 215 && rgb[1] < 130 && rgb[2] < 145)
        {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "first caller never became visible"
        );
        thread::sleep(Duration::from_millis(30));
    }
}

struct PausedUi(u32);

impl PausedUi {
    fn start(broker: u32) -> Self {
        let mut children = Vec::new();
        for task in fs::read_dir(format!("/proc/{broker}/task")).unwrap() {
            let path = task.unwrap().path().join("children");
            for pid in fs::read_to_string(path).unwrap().split_whitespace() {
                let pid: u32 = pid.parse().unwrap();
                if fs::read_to_string(format!("/proc/{pid}/comm"))
                    .is_ok_and(|name| name == "keyveil-keyring\n")
                    && fs::read(format!("/proc/{pid}/cmdline"))
                        .unwrap()
                        .split(|byte| *byte == 0)
                        .any(|arg| arg == b"--internal-ui")
                {
                    children.push(pid);
                }
            }
        }
        children.sort_unstable();
        children.dedup();
        assert_eq!(children.len(), 1, "expected the disposable active UI child");
        let paused = Self(children[0]);
        assert!(paused.signal(19), "cannot pause the disposable UI");
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if fs::read_to_string(format!("/proc/{}/status", paused.0))
                .unwrap()
                .lines()
                .any(|line| line.starts_with("State:\tT"))
            {
                return paused;
            }
            assert!(Instant::now() < deadline, "UI did not stop");
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn signal(&self, signal: c_int) -> bool {
        unsafe extern "C" {
            fn kill(pid: c_int, signal: c_int) -> c_int;
        }
        // The PID is an inspected child of this test's own disposable broker.
        unsafe { kill(self.0 as c_int, signal) == 0 }
    }
}

impl Drop for PausedUi {
    fn drop(&mut self) {
        let _ = self.signal(18);
    }
}

pub(super) fn exercise(lib: &Library, root: &Path, broker: u32) {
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
    let password = api!(
        lib,
        c"gcr_prompt_password_run",
        unsafe extern "C" fn(Object, Object, *mut Object) -> *const c_char
    );
    let password_new = api!(
        lib,
        c"gcr_prompt_set_password_new",
        unsafe extern "C" fn(Object, c_int)
    );
    let close = api!(
        lib,
        c"gcr_system_prompt_close",
        unsafe extern "C" fn(Object, Object, *mut Object) -> c_int
    );
    let unref = api!(lib, c"g_object_unref", unsafe extern "C" fn(Object));
    let new = api!(lib, c"g_cancellable_new", unsafe extern "C" fn() -> Object);
    let cancel = api!(lib, c"g_cancellable_cancel", unsafe extern "C" fn(Object));
    for round in 1..=3 {
        let confirmation = round == 3;
        assert!(wait_state(root, "idle", Duration::from_secs(5)));
        let mut first = Process(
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
        wait_visible_panel();
        assert!(first.0.try_wait().unwrap().is_none());

        let mut error = null_mut();
        let prompt = unsafe { open(3, null_mut(), &mut error) };
        assert!(!prompt.is_null() && error.is_null());
        if !confirmation {
            unsafe {
                password_new(prompt, 0);
            }
        }
        let request = unsafe { new() };
        let pointer = request as usize;
        let runtime = root.to_owned();
        let (done, response) = std::sync::mpsc::channel();
        let driver = thread::spawn(move || {
            let _cancel_on_exit = CancelOnExit {
                request: pointer,
                cancel,
            };
            let queued = wait_queue(&runtime, 1);
            let progressed = if queued {
                // No StopPrompting or cancellation: terminate the bus owner.
                first.0.kill().unwrap();
                first.0.wait().unwrap();
                let start = Instant::now();
                let promoted = wait_queue(&runtime, 0);
                println!(
                    "\nKEYVEIL_QUEUE_PROMOTED:{round}:{}ms",
                    start.elapsed().as_millis()
                );
                promoted
            } else {
                false
            };
            if progressed {
                // Promotion precedes Rune's event loop and input setup. Match
                // the existing product input driver before asking the fixture
                // to focus and type into the newly promoted dialog.
                thread::sleep(Duration::from_millis(900));
                wait_visible_panel();
                let resume = (round == 2).then(|| {
                    let paused = PausedUi::start(broker);
                    thread::spawn(move || {
                        // Delay only this UI's focus handling beyond the fixture's
                        // former 500 ms wait. The compositor keeps running.
                        thread::sleep(Duration::from_millis(800));
                        drop(paused);
                    })
                });
                if confirmation {
                    println!("\nFIXTURE keyring-allow");
                } else {
                    println!("\nFIXTURE keyring-fresh");
                }
                std::io::stdout().flush().unwrap();
                if let Some(resume) = resume {
                    resume.join().unwrap();
                    println!("\nKEYVEIL_QUEUE_UI_RESUMED:{round}");
                }
                if response.recv_timeout(Duration::from_secs(20)).is_ok() {
                    return queued && progressed;
                }
            }
            false
        });
        let accepted = unsafe {
            if confirmation {
                confirm(prompt, request, &mut error) != 0
            } else {
                let result = password(prompt, request, &mut error);
                !result.is_null() && CStr::from_ptr(result) == c"b"
            }
        };
        let _ = done.send(());
        assert!(
            driver.join().unwrap(),
            "already queued request did not progress"
        );
        assert!(error.is_null());
        assert!(
            accepted,
            "queued request did not receive the fixture response"
        );
        unsafe {
            assert_ne!(close(prompt, null_mut(), &mut error), 0);
            assert!(error.is_null());
            unref(request);
            unref(prompt);
        }
        println!("\nKEYVEIL_PRODUCT_COMPLETED:queued-disconnect-{round}");
    }
    assert!(wait_state(root, "idle", Duration::from_secs(10)));
}
