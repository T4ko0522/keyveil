//! Executed with the packaged clients in the Nix sandbox.
use std::{
    env, fs,
    io::{Read, Write},
    os::unix::net::UnixListener,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Case {
    dir: PathBuf,
    module: PathBuf,
    record: PathBuf,
    daemon: UnixListener,
}
impl Case {
    fn new() -> Self {
        let dir = env::temp_dir().join(format!(
            "keyveil-p11-test-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        fs::create_dir(dir.join("keyveil")).unwrap();
        let daemon = UnixListener::bind(dir.join("keyveil/daemon.sock")).unwrap();
        daemon.set_nonblocking(true).unwrap();
        let source = dir.join("mock.rs");
        let module = dir.join("libmock.so");
        let record = dir.join("login");
        fs::write(&source, include_str!("support/mock_module.rs")).unwrap();
        let compiler = env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        assert!(
            Command::new(compiler)
                .args(["--edition", "2024", "--crate-type", "cdylib"])
                .arg(&source)
                .arg("-o")
                .arg(&module)
                .status()
                .unwrap()
                .success()
        );
        Self {
            dir,
            module,
            record,
            daemon,
        }
    }
    fn run(&self, flags: u64, args: &[&str], input: &[u8]) -> std::process::Output {
        let tool = env::var_os("KEYVEIL_PKCS11_TOOL").expect("set KEYVEIL_PKCS11_TOOL");
        let mut command = Command::new(tool);
        command
            .args(["--module"])
            .arg(&self.module)
            .arg("--login")
            .args(args)
            .env("MOCK_TOKEN_FLAGS", flags.to_string());
        self.invoke(command, input)
    }

    fn invoke(&self, mut command: Command, input: &[u8]) -> std::process::Output {
        command
            .env("MOCK_LOGIN_RECORD", &self.record)
            .env("XDG_CONFIG_HOME", &self.dir)
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("WAYLAND_DISPLAY", "keyveil-unavailable")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        child.wait_with_output().unwrap()
    }

    // The lease server deliberately does not grant the request. Check that
    // the real packaged dialog reached it, not just that the CLI failed.
    fn requested_input(&self) -> bool {
        let Ok((mut stream, _)) = self.daemon.accept() else {
            return false;
        };
        let mut request = String::new();
        stream.read_to_string(&mut request).unwrap();
        request.contains("\"kind\":\"Interaction\"")
    }
    fn recorded(&self) -> Option<String> {
        fs::read_to_string(&self.record).ok()
    }
}
impl Drop for Case {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}
fn explain(output: &std::process::Output) -> String {
    format!(
        "status {:?}\nstdout {}\nstderr {}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}
#[test]
#[ignore = "requires the packaged pkcs11-tool"]
fn missing_pin_is_not_read_from_stdin_when_dialog_is_unavailable() {
    let case = Case::new();
    let output = case.run(0, &["--list-objects"], b"123456\n");
    assert!(!output.status.success(), "{}", explain(&output));
    assert!(case.requested_input());
    assert!(
        !String::from_utf8_lossy(&output.stdout).contains("Please enter User PIN"),
        "terminal input was requested: {}",
        explain(&output)
    );
    assert!(!case.record.exists(), "login called after dialog failure");
}

#[test]
#[ignore = "requires the packaged pkcs11-tool"]
fn key_operation_pin_requests_a_dialog_and_aborts_on_failure() {
    let case = Case::new();
    let output = case.run(
        0,
        &["--login-type", "context-specific", "--list-objects"],
        b"654321\n",
    );
    assert!(!output.status.success(), "{}", explain(&output));
    assert!(case.requested_input());
    assert!(!case.record.exists());
}

#[test]
#[ignore = "requires the packaged pkcs11-tool"]
fn explicit_pin_is_passed_to_the_module() {
    let case = Case::new();
    let output = case.run(0, &["--list-objects", "--pin", "654321"], b"");
    assert!(output.status.success(), "{}", explain(&output));
    assert_eq!(case.recorded().as_deref(), Some("1:match"));
    assert!(!case.requested_input());
}
#[test]
#[ignore = "requires the packaged pkcs11-tool"]
fn protected_authentication_path_passes_null_pin() {
    let case = Case::new();
    let output = case.run(0x100, &["--list-objects"], b"");
    assert!(output.status.success(), "{}", explain(&output));
    assert_eq!(case.recorded().as_deref(), Some("1:null"));
    assert!(!case.requested_input());
}

#[test]
#[ignore = "requires the packaged pkcs11-tool"]
fn unlock_code_is_not_requested_as_a_key_operation_pin() {
    let case = Case::new();
    let output = case.run(
        0,
        &["--login-type", "context-specific", "--unlock-pin"],
        b"",
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Please enter context specific PIN"),
        "{}",
        explain(&output)
    );
    assert!(!case.requested_input());
}

fn run_piv(case: &Case, args: &[&str], input: &[u8]) -> std::process::Output {
    let tool = env::var_os("KEYVEIL_PIV_TOOL").expect("set KEYVEIL_PIV_TOOL");
    let mut command = Command::new(tool);
    command
        .args(["--action", "verify-pin"])
        .args(args)
        .env("LD_PRELOAD", &case.module);
    case.invoke(command, input)
}

#[test]
#[ignore = "requires the packaged yubico-piv-tool"]
fn piv_dialog_failure_does_not_read_the_terminal_or_verify() {
    let case = Case::new();
    let output = run_piv(&case, &[], b"654321\n");
    assert!(!output.status.success(), "{}", explain(&output));
    assert!(case.requested_input());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("Failed to get PIN"),
        "{}",
        explain(&output)
    );
    assert!(!case.record.exists());
}

#[test]
#[ignore = "requires the packaged yubico-piv-tool"]
fn piv_stdin_input_is_passed_to_the_token() {
    let case = Case::new();
    let output = run_piv(&case, &["--stdin-input"], b"654321\n");
    assert!(output.status.success(), "{}", explain(&output));
    assert_eq!(case.recorded().as_deref(), Some("match"));
    assert!(!case.requested_input());
}
