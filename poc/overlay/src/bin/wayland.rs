//! Dedicated headless compositors only. Never inherit display or IPC sockets.
#[path = "wayland/click.rs"]
mod click;
#[path = "wayland/credentials.rs"]
mod credentials;
#[path = "wayland/edit.rs"]
mod edit;
#[path = "wayland/hyprland.rs"]
mod hyprland;
#[path = "wayland/keyboard.rs"]
mod keyboard;
#[path = "wayland/niri.rs"]
mod niri;
use std::{
    env, fs,
    io::{BufRead, BufReader},
    os::unix::fs::{FileTypeExt, PermissionsExt},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
struct Root(PathBuf);
struct Sway {
    launcher: Process,
    exit: Command,
}
impl Drop for Sway {
    fn drop(&mut self) {
        // Nix can wrap Sway in another process. Shut down the compositor
        // through its own socket before the launcher and runtime dir disappear.
        let _ = self.exit.status();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(3) {
            if let Ok(Some(_)) = self.launcher.0.try_wait() {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        if !thread::panicking() {
            panic!("private Sway did not exit");
        }
    }
}
impl Drop for Root {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
#[track_caller]
fn await_value<T>(mut f: impl FnMut() -> Option<T>) -> T {
    let start = Instant::now();
    loop {
        if let Some(value) = f() {
            return value;
        }
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "isolated compositor timeout"
        );
        thread::sleep(Duration::from_millis(30));
    }
}
fn socket(root: &Path, prefix: &str) -> PathBuf {
    await_value(|| {
        fs::read_dir(root)
            .unwrap()
            .flatten()
            .find(|entry| {
                entry.file_name().to_string_lossy().starts_with(prefix)
                    && entry.file_type().unwrap().is_socket()
            })
            .map(|e| e.path())
    })
}
fn region(line: &str) -> Option<[i32; 4]> {
    let (_, body) = line.split_once("wl_region")?;
    let (_, args) = body.split_once(".add(")?;
    args.strip_suffix(')')?
        .split(',')
        .map(|n| n.trim().parse().ok())
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}
fn main() {
    if env::args().nth(1).as_deref() == Some("--focus-result") {
        let code = Command::new(env::args_os().nth(2).unwrap())
            .arg("focus")
            .status()
            .unwrap()
            .code()
            .unwrap();
        fs::write(env::args_os().nth(3).unwrap(), code.to_string()).unwrap();
        return;
    }
    if env::args().nth(1).as_deref() == Some("--idle") {
        thread::sleep(Duration::from_secs(90));
        return;
    }
    let preview = fs::canonicalize(env::args_os().nth(1).expect("preview binary")).unwrap();
    let basic = env::args().nth(2).as_deref() == Some("--basic");
    // Hyprland appends its instance signature to the Unix socket path.
    let root = env::temp_dir().join(format!("kv-w-{}", std::process::id()));
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(&root).unwrap();
    let _cleanup = Root(root.clone());
    let run = |name: &Path| {
        let mut c = Command::new(name);
        c.env_clear()
            .current_dir(&root)
            .env("PATH", env::var_os("PATH").unwrap())
            .env("HOME", &root)
            .env("XDG_CONFIG_HOME", &root)
            .env("XDG_RUNTIME_DIR", &root)
            .env("LANG", "C.UTF-8")
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        c
    };
    fs::create_dir(root.join("keyveil")).unwrap();
    if env::args().nth(2).as_deref() == Some("--hyprland") {
        return hyprland::exercise(&root, &preview, run);
    }
    if env::args().nth(2).as_deref() == Some("--niri") {
        return niri::exercise(&root, &preview, run);
    }
    fs::write(
        root.join("config"),
        "xwayland disable\noutput * mode 1280x720\nfocus_follows_mouse no\ndefault_border none\n",
    )
    .unwrap();
    fs::write(
        root.join("keyveil/config.toml"),
        format!(
            "[overlay]\noutput = 'HEADLESS-1'\nhide_on_fullscreen = {}\n",
            !basic
        ),
    )
    .unwrap();
    let launcher = Process(
        run(Path::new("sway"))
            .env("WLR_BACKENDS", "headless")
            .env("WLR_HEADLESS_OUTPUTS", "2")
            .env("WLR_RENDERER", "pixman")
            .args(["-c", "config"])
            .spawn()
            .unwrap(),
    );
    let ipc = socket(&root, "sway-ipc.");
    let mut exit = run(Path::new("swaymsg"));
    exit.arg("-s").arg(&ipc).arg("exit").stderr(Stdio::null());
    let _sway = Sway { launcher, exit };
    let wayland = socket(&root, "wayland-");
    if let Some(mode @ ("--credentials" | "--pinentry")) = env::args().nth(2).as_deref() {
        let daemon = fs::canonicalize(env::args_os().nth(3).expect("keyveild binary")).unwrap();
        return credentials::exercise(&root, &wayland, &preview, &daemon, mode, run);
    }
    if env::args().nth(2).as_deref() == Some("--timing") {
        let status = run(&preview)
            .env("WAYLAND_DISPLAY", &wayland)
            .env(
                "LD_LIBRARY_PATH",
                env::var_os("LD_LIBRARY_PATH").unwrap_or_default(),
            )
            .arg("--isolated")
            .stdout(Stdio::inherit())
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    // Headless Sway needs a virtual pointer before it dispatches seat cursor events.
    let (_connection, _device) = pointer(&wayland);
    let client = |name: &Path| {
        let mut c = run(name);
        c.env("WAYLAND_DISPLAY", &wayland).env("SWAYSOCK", &ipc);
        c
    };
    let msg = |arg: &str| {
        let out = client(Path::new("swaymsg"))
            .args(["-q", arg])
            .status()
            .unwrap();
        assert!(out.success(), "IPC failed: {arg}");
    };
    let mut windows = Vec::new();
    let trace = click::Trace::default();
    for n in [1, 2] {
        msg(&format!("focus output HEADLESS-{n}"));
        let id = format!("probe{n}");
        let mut window = Process(
            client(Path::new("foot"))
                .env("WAYLAND_DEBUG", "client")
                .stderr(Stdio::piped())
                .args(["-a", &id])
                .arg(env::current_exe().unwrap())
                .arg("--idle")
                .spawn()
                .unwrap(),
        );
        trace.background(window.0.stderr.take().unwrap());
        windows.push(window);
        await_value(|| {
            let out = client(Path::new("swaymsg"))
                .args(["-rt", "get_tree"])
                .stdout(Stdio::piped())
                .output()
                .unwrap();
            String::from_utf8_lossy(&out.stdout)
                .contains(&id)
                .then_some(())
        });
    }
    let focused = |name: &str| {
        await_value(|| {
            let out = client(Path::new("swaymsg"))
                .args(["-rt", "get_tree"])
                .stdout(Stdio::piped())
                .output()
                .unwrap();
            let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
            fn has(v: &serde_json::Value, n: &str) -> bool {
                (v["app_id"] == n && v["focused"] == true)
                    || v["nodes"]
                        .as_array()
                        .is_some_and(|nodes| nodes.iter().any(|x| has(x, n)))
            }
            has(&v, name).then_some(())
        })
    };
    msg("focus output HEADLESS-1");
    focused("probe1");
    let mut c = client(&preview);
    for key in ["LD_LIBRARY_PATH", "KEYVEIL_FONT", "KEYVEIL_CODE_FONT"] {
        if let Some(val) = env::var_os(key) {
            c.env(key, val);
        }
    }
    if env::args().nth(2).as_deref() == Some("--askpass") {
        let desktop = SwayDesktop {
            offset: output_x(&client),
            msg,
            client: &client,
        };
        return keyboard::exercise(&root, &wayland, c, client, desktop, trace);
    }
    let mut panel = Process(
        c.env("WAYLAND_DEBUG", "client")
            .args(["--overlay", "agent"])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let stderr = panel.0.stderr.take().unwrap();
    let reader = trace.panel(stderr);
    let frame = || {
        capture(&client, |pixels| {
            pixels
                .as_chunks::<3>()
                .0
                .iter()
                .take(1280 * 280)
                .filter(|p| p.iter().all(|c| *c < 10))
                .count()
        })
    };
    let shown = await_value(|| {
        assert!(panel.0.try_wait().unwrap().is_none());
        let n = frame();
        (n > 50000).then_some(n)
    });
    focused("probe1");
    msg("focus output HEADLESS-2");
    focused("probe2");
    assert!(frame() > 30000);
    msg("focus output HEADLESS-1");
    focused("probe1");
    if !basic {
        msg("fullscreen enable");
        await_value(|| (frame() < 10000).then_some(()));
        focused("probe1");
        msg("fullscreen disable");
        await_value(|| (frame() > 30000).then_some(()));
        focused("probe1");
    }
    let offset = output_x(&client);
    if env::args().nth(2).as_deref() == Some("--edit") {
        return edit::exercise(&root, &wayland, &client, frame);
    }
    let cursor = |x: i64, y: i64| msg(&format!("seat seat0 cursor set {} {y}", offset + x));
    // With a 644px surface centered on the 1280px output the collapse control is at (862,20).
    cursor(862, 20);
    thread::sleep(Duration::from_millis(100));
    msg("seat seat0 cursor press button1");
    msg("seat seat0 cursor release button1");
    cursor(50, 500);
    await_value(|| (frame() < 30000).then_some(()));
    thread::sleep(Duration::from_millis(400));
    cursor(640, 20);
    await_value(|| (frame() > 50000).then_some(()));
    cursor(50, 500);
    await_value(|| (frame() < 30000).then_some(()));
    click::exercise(&trace, output_x(&client), &msg);
    drop(panel);
    reader.join().unwrap();
    let (rects, commits, enters) = trace.summary();
    println!(
        "panel_pixels={shown} input_updates={commits} rectangles={} keyboard_enters={enters}",
        rects.len()
    );

    // The interpolated header must remain bounded and issue intermediate regions.
    let widths: std::collections::BTreeSet<_> = rects
        .iter()
        .filter(|r| r[1] == 4 && r[2] > 300)
        .map(|r| r[2])
        .collect();
    assert!(widths.len() > 2 && widths.contains(&564) && widths.iter().any(|w| *w < 380));
    assert!(
        rects
            .iter()
            .all(|[x, y, w, h]| *x >= 0 && *y >= 0 && x + w <= 644 && y + h <= 328)
    );
    println!("distinct header widths={}", widths.len());
    assert!(commits > 1 && !rects.is_empty());
}
#[cfg(test)]
#[test]
fn region_parser_ignores_other_protocol_messages() {
    assert_eq!(
        region(" -> wl_region#9.add(4, 8, 100, 20)"),
        Some([4, 8, 100, 20])
    );
    assert_eq!(region(" -> wl_surface#2.commit()"), None);
}

struct Seat;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Seat {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
wayland_client::delegate_noop!(Seat: ignore ZwlrVirtualPointerManagerV1);
wayland_client::delegate_noop!(Seat: ignore ZwlrVirtualPointerV1);
fn pointer(socket: &Path) -> (Connection, ZwlrVirtualPointerV1) {
    let conn =
        Connection::from_socket(std::os::unix::net::UnixStream::connect(socket).unwrap()).unwrap();
    let (globals, queue) = registry_queue_init::<Seat>(&conn).unwrap();
    let q = queue.handle();
    let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&q, 1..=2, ()).unwrap();
    let device = manager.create_virtual_pointer(None, &q, ());
    conn.roundtrip().unwrap();
    (conn, device)
}

struct SwayDesktop<'a, M> {
    offset: i64,
    msg: M,
    client: &'a dyn Fn(&Path) -> Command,
}
impl<M: Fn(&str)> keyboard::Desktop for SwayDesktop<'_, M> {
    fn output(&self) -> &str {
        "HEADLESS-1"
    }
    fn move_to(&self, x: i64, y: i64) {
        (self.msg)(&format!("seat seat0 cursor set {} {y}", self.offset + x));
    }
    fn click(&self) {
        (self.msg)("seat seat0 cursor press button1");
        (self.msg)("seat seat0 cursor release button1");
    }
    fn layout(&self) -> String {
        let out = (self.client)(Path::new("swaymsg"))
            .args(["-rt", "get_inputs"])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        let inputs: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        inputs
            .as_array()
            .unwrap()
            .iter()
            .find(|v| v["type"] == "keyboard")
            .unwrap()["xkb_active_layout_name"]
            .as_str()
            .unwrap()
            .to_owned()
    }
}

fn capture<T>(client: &impl Fn(&Path) -> Command, measure: impl FnOnce(&[u8]) -> T) -> T {
    capture_output(client, "HEADLESS-1", measure)
}
fn capture_output<T>(
    client: &impl Fn(&Path) -> Command,
    output: &str,
    measure: impl FnOnce(&[u8]) -> T,
) -> T {
    let out = client(Path::new("grim"))
        .args(["-o", output, "-t", "ppm", "-"])
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    assert!(out.status.success());
    let pixels = out.stdout.splitn(4, |c| *c == b'\n').nth(3).unwrap();
    assert_eq!(pixels.len(), 1280 * 720 * 3);
    measure(pixels)
}
fn output_x(client: &impl Fn(&Path) -> Command) -> i64 {
    let outputs = client(Path::new("swaymsg"))
        .args(["-rt", "get_outputs"])
        .stdout(Stdio::piped())
        .output()
        .unwrap();
    let outputs: serde_json::Value = serde_json::from_slice(&outputs.stdout).unwrap();
    outputs
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == "HEADLESS-1")
        .unwrap()["rect"]["x"]
        .as_i64()
        .unwrap()
}
