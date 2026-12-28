//! Typed synthetic input for disposable guest compositors only.
#[path = "../../../../../virtual_keyboard.rs"]
mod device;
use super::{SW, status, wait_for};
use std::{
    env,
    path::Path,
    process::Command,
    thread,
    time::{Duration, Instant},
};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Action {
    Submit,
    Cancel,
    Lock,
    Disconnect,
}

pub(super) fn enter(action: Action, text: &str) {
    type_input(action, text, &keyboard());
}

pub(super) fn keyboard() -> impl Fn(u32) {
    let socket = env::var_os("WAYLAND_DISPLAY").unwrap();
    keyboard_at(Path::new(&socket))
}

pub(crate) fn keyboard_at(socket: &Path) -> impl Fn(u32) + use<> {
    let runtime = env::var_os("XDG_RUNTIME_DIR").unwrap();
    let (connection, keyboard) = device::keyboard(socket, Path::new(&runtime));
    let start = Instant::now();
    move |code| {
        let ms = start.elapsed().as_millis() as u32;
        keyboard.key(ms, code, 1);
        keyboard.key(ms + 1, code, 0);
        connection.roundtrip().unwrap();
        thread::sleep(Duration::from_millis(42));
    }
}

pub(super) fn type_input(action: Action, text: &str, key: &impl Fn(u32)) {
    println!("KEYVEIL_INPUT action={action:?}");
    // The lease may precede the first rendered frame by seconds on a cold boot.
    wait_for("prompt frame", || {
        assert_eq!(
            status()["state"],
            "active",
            "interaction ended before showing input"
        );
        frame().0 > 40
    });
    thread::sleep(Duration::from_millis(350));
    assert!(
        Command::new(format!("{SW}/keyveil"))
            .arg("focus")
            .status()
            .unwrap()
            .success(),
        "focus rejected, state={}",
        status()["state"]
    );
    thread::sleep(Duration::from_millis(450));
    let before = frame().1;
    for byte in text.bytes() {
        assert!(byte.is_ascii_digit());
        key(if byte == b'0' {
            11
        } else {
            u32::from(byte - b'1') + 2
        });
    }
    let started = Instant::now();
    loop {
        let after = frame().1;
        if after > before + 20 {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "no field change after input"
        );
        thread::sleep(Duration::from_millis(30));
    }
    match action {
        Action::Submit => key(28),
        Action::Cancel => key(1),
        Action::Lock => {
            let session = env::var("XDG_SESSION_ID").unwrap();
            assert!(
                Command::new(format!("{SW}/loginctl"))
                    .args(["lock-session", &session])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        Action::Disconnect => (), // The caller owns the response channel.
    }
}

fn frame() -> (usize, usize) {
    let pixels = screen(None);
    let rows = pixels.as_chunks::<3>().0.as_chunks::<1280>().0;
    let header = rows[..45]
        .iter()
        .flat_map(|row| &row[340..940])
        .filter(|p| p[0] > 170)
        .count();
    let field = rows[65..225]
        .iter()
        .flat_map(|row| &row[354..630])
        .filter(|p| p[0] > 170)
        .count();
    (header, field)
}

pub(crate) fn screen(display: Option<&Path>) -> Vec<u8> {
    // Inspect only the test compositor in memory. Leave no screenshot on disk.
    let mut command = Command::new(format!("{SW}/grim"));
    if let Some(display) = display {
        command.env("WAYLAND_DISPLAY", display);
    }
    let output = command
        .args(["-o", "HEADLESS-1", "-t", "ppm", "-"])
        .output()
        .unwrap();
    assert!(output.status.success());
    let pixels = output.stdout.splitn(4, |b| *b == b'\n').nth(3).unwrap();
    assert_eq!(pixels.len(), 1280 * 720 * 3);
    pixels.to_vec()
}
