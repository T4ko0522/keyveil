//! Exercise only the isolated Sway seat and its private clipboard.
use super::*;
use wayland_client::protocol::wl_pointer::ButtonState;

pub(super) fn exercise(
    root: &Path,
    socket: &Path,
    client: &impl Fn(&Path) -> Command,
    frame: impl Fn() -> usize,
) {
    let (conn, kb) = keyboard::keyboard(socket, root);
    let (pointer_conn, mouse) = pointer(socket);
    let offset = u32::try_from(output_x(client)).unwrap();
    let started = Instant::now();
    let now = || started.elapsed().as_millis() as u32;
    let flush = || {
        mouse.frame();
        pointer_conn.roundtrip().unwrap();
        thread::sleep(Duration::from_millis(45));
    };
    let cursor = |x: u32, y: u32| {
        mouse.motion_absolute(now(), offset + x, y, 2560, 720);
        flush();
    };
    let press = || {
        mouse.button(now(), 272, ButtonState::Pressed);
        flush();
    };
    let release = || {
        mouse.button(now(), 272, ButtonState::Released);
        flush();
    };
    let clipboard = || {
        let result = client(Path::new("wl-paste"))
            .arg("--no-newline")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .output()
            .unwrap();
        result.status.success().then_some(result.stdout)
    };
    let copy = || {
        kb.key(now(), 29, 1);
        kb.modifiers(4, 0, 0, 0);
        kb.key(now(), 46, 1);
        kb.key(now(), 46, 0);
        kb.modifiers(0, 0, 0, 0);
        kb.key(now(), 29, 0);
        conn.roundtrip().unwrap();
    };
    // Wait for the copy icon in the fixture's 604px Agent panel.
    await_value(|| {
        capture(client, |p| {
            let pixels = p.as_chunks::<3>().0.as_chunks::<1280>().0;
            (pixels[120..140]
                .iter()
                .flat_map(|row| &row[885..905])
                .filter(|c| c[0] > 150)
                .count()
                > 24)
                .then_some(())
        })
    });
    assert!(clipboard().is_none());
    let expected = br#"sudo -k -- /usr/bin/printf "hello" """#;
    cursor(895, 130);
    press();
    release();
    await_value(|| clipboard().filter(|text| text == expected));
    println!("full_copy=true");
    cursor(382, 130);
    for _ in 0..2 {
        press();
        release();
    }
    copy();
    await_value(|| clipboard().filter(|text| text == b"sudo"));
    println!("word_copy=true");
    thread::sleep(Duration::from_millis(500));
    cursor(373, 130);
    press();
    cursor(402, 130);
    cursor(440, 130);
    release();
    copy();
    let selection = await_value(|| {
        clipboard().filter(|text| {
            text.len() > 4 && text.len() < expected.len() && expected.starts_with(text)
        })
    });
    println!("drag_copy_bytes={}", selection.len());
    // First line of the fixture details starts with Japanese text.
    cursor(360, 56);
    press();
    cursor(383, 56);
    cursor(402, 56);
    release();
    copy();
    await_value(|| {
        clipboard().filter(|text| {
            !text.is_empty()
                && "模擬要求 · 認証と実行は行いません"
                    .as_bytes()
                    .starts_with(text)
        })
    });
    println!("details_copy=true");
    cursor(640, 31);
    press();
    cursor(640, 18);
    cursor(640, 5);
    release();
    cursor(50, 500);
    await_value(|| (frame() < 30000).then_some(()));
    println!("drag_collapse=true");
}
