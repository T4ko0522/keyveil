//! Run Hyprland as a client of an isolated headless Wayland compositor.
use super::*;
use keyboard::Desktop;

pub(super) fn exercise(root: &Path, preview: &Path, run: impl Fn(&Path) -> Command) {
    assert!(
        root.is_absolute(),
        "use an absolute TMPDIR such as /dev/shm"
    );
    let parent = root.join("parent");
    fs::create_dir(&parent).unwrap();
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o700)).unwrap();
    let mut bus = Process(
        run(Path::new("dbus-daemon"))
            .args(["--session", "--nofork", "--print-address=1"])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut address = String::new();
    BufReader::new(bus.0.stdout.take().unwrap())
        .read_line(&mut address)
        .unwrap();
    let address = address.trim();
    assert!(address.starts_with("unix:"));
    let _parent = Process(
        run(Path::new("kwin_wayland"))
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("XDG_RUNTIME_DIR", &parent)
            .args([
                "--virtual",
                "--width",
                "1280",
                "--height",
                "720",
                "--socket",
                "wayland-test",
            ])
            .spawn()
            .unwrap(),
    );
    let parent_display = socket(&parent, "wayland-");
    fs::write(
        root.join("hyprland.lua"),
        r#"
hl.monitor({output="",mode="1280x720@60",position="auto",scale=1})
hl.config({
    input={kb_layout="us,de"},
    animations={enabled=false},
    misc={disable_watchdog_warning=true,disable_hyprland_logo=true,disable_splash_rendering=true},
    xwayland={enabled=false}
})
"#,
    )
    .unwrap();
    let mut hypr = Process(
        run(Path::new("Hyprland"))
            .env("WAYLAND_DISPLAY", parent_display)
            .env("HYPRLAND_NO_SD_VARS", "1")
            .env("HYPRLAND_NO_SD_NOTIFY", "1")
            .env("HYPRLAND_NO_SD_TARGET", "1")
            .env("HYPRLAND_NO_CRASHREPORTER", "1")
            .env("AQ_DRM_DEVICES", root.join("no-drm"))
            .env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("LIBSEAT_BACKEND", "seatd")
            .env("SEATD_SOCK", root.join("no-seat"))
            .args(["--config", "hyprland.lua"])
            .spawn()
            .unwrap(),
    );
    let sig = await_value(|| {
        assert!(hypr.0.try_wait().unwrap().is_none(), "Hyprland exited");
        fs::read_dir(root.join("hypr"))
            .ok()?
            .flatten()
            .find(|e| {
                let socket = e.path().join(".socket.sock");
                assert!(
                    std::os::unix::net::SocketAddr::from_pathname(&socket).is_ok(),
                    "use a shorter TMPDIR such as /dev/shm"
                );
                socket.exists()
            })
            .map(|e| e.file_name())
    });
    let display = socket(root, "wayland-");
    let client = |p: &Path| {
        let mut c = run(p);
        c.env("DBUS_SESSION_BUS_ADDRESS", address)
            .env("DBUS_SYSTEM_BUS_ADDRESS", "unix:path=/nonexistent")
            .env("WAYLAND_DISPLAY", &display)
            .env("HYPRLAND_INSTANCE_SIGNATURE", &sig);
        c
    };
    let shell = Hypr { client: &client };
    let monitors = shell.query("monitors");
    assert_eq!(monitors[0]["hardwareDetails"]["backend"], "wayland");
    assert_eq!(monitors[0]["name"], PRIMARY);
    assert!(
        shell
            .query("configerrors")
            .as_array()
            .unwrap()
            .iter()
            .all(|e| e == "")
    );
    // The startup banner overlaps the area sampled for keyboard layout changes.
    shell.ctl(&["dismissnotify"]);
    let app = || {
        let mut command = client(preview);
        for key in ["LD_LIBRARY_PATH", "KEYVEIL_FONT", "KEYVEIL_CODE_FONT"] {
            if let Some(val) = env::var_os(key) {
                command.env(key, val);
            }
        }
        command
    };
    let mode = env::args().nth(3);
    if mode.as_deref() == Some("--timing") {
        assert!(app().stdout(Stdio::inherit()).status().unwrap().success());
        return;
    }
    if mode.as_deref() == Some("--shortcut") {
        let (conn, kb) = keyboard::keyboard(&display, root);
        let askpass = app();
        let live = keyboard::focus::Fixture::start(root, &askpass, &client, true);
        let marker = root.join("focus-result");
        let cli = preview.parent().unwrap().join("keyveil");
        let quote = |p: &Path| format!("'{}'", p.display().to_string().replace('\'', "'\"'\"'"));
        let command = format!(
            "{} --focus-result {} {}",
            quote(&env::current_exe().unwrap()),
            quote(&cli),
            quote(&marker)
        );
        let lua = format!(
            "hl.bind('F12', hl.dsp.exec_cmd({}))",
            serde_json::to_string(&command).unwrap()
        );
        assert_eq!(shell.ctl(&["eval", &lua]).trim(), "ok");
        let press = |expected: i32| {
            let _ = fs::remove_file(&marker);
            kb.key(100, 88, 1);
            kb.key(101, 88, 0);
            conn.roundtrip().unwrap();
            assert_eq!(
                await_value(|| fs::read_to_string(&marker).ok()),
                expected.to_string()
            );
        };
        press(1);
        let mut dialog = Process(
            app()
                .arg("Fixture")
                .env("WAYLAND_DEBUG", "client")
                .stderr(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let err = dialog.0.stderr.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                if line.contains("set_keyboard_interactivity(2)") {
                    let _ = tx.send(false);
                }
                if line.contains("wl_keyboard") && line.contains(".enter(") {
                    let _ = tx.send(true);
                }
            }
        });
        assert!(!rx.recv_timeout(Duration::from_secs(3)).unwrap());
        assert!(!rx.recv_timeout(Duration::from_secs(3)).unwrap());
        thread::sleep(Duration::from_millis(400));
        assert!(rx.try_recv().is_err());
        press(0);
        assert!(rx.recv_timeout(Duration::from_secs(3)).unwrap());
        live.revoke();
        assert_eq!(await_value(|| dialog.0.try_wait().unwrap()).code(), Some(1));
        press(1);
        live.verify_return(&client);
        println!("shortcut_idle_rejected=true shortcut_focused=true shortcut_locked_rejected=true");
        return;
    }
    let trace = click::Trace::default();
    let mut term = Process(
        client(Path::new("foot"))
            .env("WAYLAND_DEBUG", "client")
            .stderr(Stdio::piped())
            .args(["-a", "kv"])
            .arg(env::current_exe().unwrap())
            .arg("--idle")
            .spawn()
            .unwrap(),
    );
    trace.background(term.0.stderr.take().unwrap());
    await_value(|| (shell.query("activewindow")["class"] == "kv").then_some(()));
    fs::write(root.join("keyveil/config.toml"),"[overlay]\nfollow_active_output=true\nhide_on_fullscreen=true\n[overlay.monitors.KV-2]\nscale=1.25\n").unwrap();
    let (conn, mouse) = pointer(&display);
    let desktop = SeatControl {
        shell: &shell,
        conn,
        mouse,
        clock: Instant::now(),
    };
    if mode.is_some() {
        return keyboard::exercise(root, &display, app(), client, desktop, trace);
    }
    shell.panels(app, trace, &desktop);
}

const PRIMARY: &str = "WAYLAND-1";
struct Hypr<'a> {
    client: &'a dyn Fn(&Path) -> Command,
}
impl Hypr<'_> {
    fn ctl(&self, args: &[&str]) -> String {
        let output = (self.client)(Path::new("hyprctl"))
            .args(args)
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        let data = String::from_utf8(output.stdout).unwrap();
        assert!(output.status.success(), "hyprctl {args:?}: {data}");
        data
    }
    fn query(&self, q: &str) -> serde_json::Value {
        serde_json::from_str(&self.ctl(&["-j", q])).unwrap()
    }
    fn dispatch(&self, action: &str) {
        assert_eq!(
            self.ctl(&["eval", &format!("hl.dispatch(hl.dsp.{action})")])
                .trim(),
            "ok"
        );
    }
    #[track_caller]
    fn layer(&self, panel: &mut Process, expected: Option<(&str, i64, i64)>) {
        await_value(|| {
            assert!(panel.0.try_wait().unwrap().is_none(), "preview exited");
            let layers = self.query("layers");
            let found: Vec<_> = layers
                .as_object()
                .unwrap()
                .iter()
                .flat_map(|(name, output)| {
                    output["levels"]["3"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .filter(|l| l["namespace"] == "Keyveil")
                        .map(move |l| {
                            (
                                name.as_str(),
                                l["w"].as_i64().unwrap(),
                                l["h"].as_i64().unwrap(),
                            )
                        })
                })
                .collect();
            (found.as_slice() == expected.as_slice()).then_some(())
        });
    }
    fn panels(&self, app: impl Fn() -> Command, trace: click::Trace, desktop: &SeatControl) {
        let primary = Some((PRIMARY, 644, 328));
        let mut panel = Process(
            app()
                .env("WAYLAND_DEBUG", "client")
                .stderr(Stdio::piped())
                .args(["--overlay", "agent"])
                .spawn()
                .unwrap(),
        );
        let reader = trace.panel(panel.0.stderr.take().unwrap());
        self.layer(&mut panel, primary);
        let lit = || {
            capture_output(&self.client, PRIMARY, |pixels| {
                pixels
                    .as_chunks::<3>()
                    .0
                    .iter()
                    .take(1280 * 170)
                    .filter(|p| p[0] > 170)
                    .count()
            })
        };
        await_value(|| (lit() > 300).then_some(()));
        // Inside the layer's bounding box but below its interactive card.
        desktop.move_to(600, 305);
        thread::sleep(Duration::from_millis(100));
        desktop.click();
        await_value(|| (trace.background_clicks() == 1).then_some(()));
        println!("primary_visible=true pointer_pass_through=true");
        self.dispatch(r#"window.fullscreen({mode="maximized"})"#);
        assert_eq!(self.query("activewindow")["fullscreen"], 1);
        thread::sleep(Duration::from_millis(600));
        self.layer(&mut panel, primary);
        self.dispatch("window.fullscreen()");
        assert_eq!(self.query("activewindow")["fullscreen"], 2);
        self.layer(&mut panel, None);
        println!("maximize_visible=true fullscreen_hidden=true");
        self.dispatch(r#"focus({workspace="name:other"})"#);
        self.layer(&mut panel, primary);
        self.dispatch("focus({workspace=1})");
        self.layer(&mut panel, None);
        self.dispatch(r#"window.move({workspace="special:test"})"#);
        assert_eq!(
            self.query("monitors")[0]["specialWorkspace"]["address"],
            "special:test"
        );
        thread::sleep(Duration::from_millis(600));
        self.layer(&mut panel, None);
        self.dispatch(r#"workspace.toggle_special("test")"#);
        self.layer(&mut panel, primary);
        self.dispatch(r#"workspace.toggle_special("test")"#);
        self.layer(&mut panel, None);
        self.dispatch("window.fullscreen()");
        self.layer(&mut panel, primary);
        assert_eq!(self.query("activewindow")["class"], "kv");
        println!("named_workspace=true special_workspace=true focus_preserved=true");
        assert_eq!(
            self.ctl(&["output", "create", "headless", "KV-2"]).trim(),
            "ok"
        );
        self.ctl(&[
            "eval",
            r#"hl.monitor({output="KV-2",mode="1600x900@60",position="1280x0",scale=1.25})"#,
        ]);
        self.dispatch(r#"focus({monitor="KV-2"})"#);
        thread::sleep(Duration::from_millis(500));
        self.layer(&mut panel, primary);
        let monitors = self.query("monitors");
        let secondary = monitors
            .as_array()
            .unwrap()
            .iter()
            .find(|m| m["name"] == "KV-2")
            .unwrap();
        assert_eq!(secondary["width"], 1600);
        assert_eq!(secondary["height"], 900);
        assert_eq!(secondary["scale"], 1.25);
        assert_eq!(secondary["focused"], true);
        drop(panel);
        reader.join().unwrap();
        assert_eq!(trace.summary().2, 0);
        let mut second = Process(app().args(["--overlay", "agent"]).spawn().unwrap());
        self.layer(&mut second, Some(("KV-2", 805, 410)));
        println!("stable_output=true next_request_on_secondary=true scale_1_25=true");
        assert_eq!(self.ctl(&["output", "remove", "KV-2"]).trim(), "ok");
        self.layer(&mut second, primary);
        assert_eq!(
            self.ctl(&["output", "create", "headless", "KV-2"]).trim(),
            "ok"
        );
        self.layer(&mut second, Some(("KV-2", 805, 410)));
        println!("removed_fallback=true reconnected=true");
    }
}
struct SeatControl<'a> {
    shell: &'a Hypr<'a>,
    conn: Connection,
    mouse: ZwlrVirtualPointerV1,
    clock: Instant,
}
impl keyboard::Desktop for SeatControl<'_> {
    fn output(&self) -> &str {
        PRIMARY
    }
    fn move_to(&self, x: i64, y: i64) {
        self.mouse.motion_absolute(
            self.clock.elapsed().as_millis() as u32,
            x as u32,
            y as u32,
            1280,
            720,
        );
        self.mouse.frame();
        self.conn.roundtrip().unwrap();
    }
    fn click(&self) {
        use wayland_client::protocol::wl_pointer::ButtonState;
        for state in [ButtonState::Pressed, ButtonState::Released] {
            self.mouse
                .button(self.clock.elapsed().as_millis() as u32, 0x110, state);
            self.mouse.frame();
            self.conn.roundtrip().unwrap();
        }
    }
    fn layout(&self) -> String {
        let devices = self.shell.query("devices");
        let keys = devices["keyboards"].as_array().unwrap();
        let label = keys[0]["active_keymap"].as_str().unwrap();
        assert!(keys.iter().all(|k| k["active_keymap"] == label));
        label.to_owned()
    }
    fn switch_layout(&self) {
        // Set the parent seat and virtual keyboard to the same layout.
        self.shell.ctl(&["switchxkblayout", "all", "1"]);
    }
}
