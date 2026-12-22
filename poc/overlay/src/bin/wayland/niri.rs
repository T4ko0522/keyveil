use super::*;

pub(super) fn exercise(root: &Path, preview: &Path, run: impl Fn(&Path) -> Command) {
    let mut xserver = Process(
        run(Path::new("Xvfb"))
            .args([
                "-displayfd",
                "1",
                "-terminate",
                "-nolisten",
                "tcp",
                "-screen",
                "0",
                "1280x720x24",
            ])
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut number = String::new();
    BufReader::new(xserver.0.stdout.take().unwrap())
        .read_line(&mut number)
        .unwrap();
    let display = number.trim().parse::<u32>().unwrap();
    let shortcut = env::args().nth(3).as_deref() == Some("--shortcut");
    let marker = root.join("focus-result");
    let cli = preview.parent().unwrap().join("keyveil");
    let binding = if shortcut {
        let args = [
            env::current_exe().unwrap(),
            PathBuf::from("--focus-result"),
            cli,
            marker.clone(),
        ];
        let args = args
            .iter()
            .map(|p| serde_json::to_string(&p.display().to_string()).unwrap())
            .collect::<Vec<_>>()
            .join(" ");
        format!("binds {{ F12 {{ spawn {args}; }}; }}\n")
    } else {
        String::new()
    };
    fs::write(
        root.join("config.kdl"),
        format!("xwayland-satellite {{ off; }}\nanimations {{ off; }}\nhotkey-overlay {{ skip-at-startup; }}\n{binding}"),
    )
    .unwrap();
    let niri = Process(
        run(Path::new("niri"))
            .env("DISPLAY", format!(":{display}"))
            .env("LIBGL_ALWAYS_SOFTWARE", "1")
            .env(
                "LD_LIBRARY_PATH",
                env::var_os("KEYVEIL_NIRI_LIBS").unwrap_or_default(),
            )
            .args(["--config", "config.kdl"])
            .spawn()
            .unwrap(),
    );
    let wayland = socket(root, "wayland-");
    let ipc = socket(root, "niri.");
    let client = |exe: &Path| {
        let mut c = run(exe);
        c.env("WAYLAND_DISPLAY", &wayland).env("NIRI_SOCKET", &ipc);
        for key in ["LD_LIBRARY_PATH", "KEYVEIL_FONT", "KEYVEIL_CODE_FONT"] {
            if let Some(v) = env::var_os(key) {
                c.env(key, v);
            }
        }
        c
    };
    let query = |name: &str| -> serde_json::Value {
        let reply = client(Path::new("niri"))
            .args(["msg", "-j", name])
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        assert!(reply.status.success(), "Niri query failed: {name}");
        serde_json::from_slice(&reply.stdout).unwrap()
    };
    if shortcut {
        let askpass = client(preview);
        let live = keyboard::focus::Fixture::start(root, &askpass, &client, true);
        let press = |expected: i32| {
            let _ = fs::remove_file(&marker);
            assert!(
                run(Path::new("xdotool"))
                    .env("DISPLAY", format!(":{display}"))
                    .args([
                        "search",
                        "--onlyvisible",
                        "--name",
                        ".",
                        "windowfocus",
                        "key",
                        "F12"
                    ])
                    .status()
                    .unwrap()
                    .success()
            );
            let result = await_value(|| fs::read_to_string(&marker).ok());
            assert_eq!(result, expected.to_string());
        };
        press(1);
        assert_eq!(query("layers").as_array().unwrap().len(), 0);
        let mut dialog = Process(
            client(preview)
                .arg("Fixture")
                .env("WAYLAND_DEBUG", "client")
                .stderr(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .unwrap(),
        );
        let (sender, receiver) = std::sync::mpsc::channel();
        let err = dialog.0.stderr.take().unwrap();
        thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                if line.contains("wl_keyboard") && line.contains(".enter(") {
                    let _ = sender.send(());
                }
            }
        });
        await_value(|| {
            assert!(
                dialog.0.try_wait().unwrap().is_none(),
                "AskPass exited before mapping"
            );
            (query("layers").as_array().unwrap().len() == 1).then_some(())
        });
        thread::sleep(Duration::from_millis(400));
        assert!(receiver.try_recv().is_err());
        press(0);
        receiver.recv_timeout(Duration::from_secs(3)).unwrap();
        live.revoke();
        assert_eq!(await_value(|| dialog.0.try_wait().unwrap()).code(), Some(1));
        press(1);
        live.verify_return(&client);
        println!("shortcut_idle_rejected=true shortcut_focused=true shortcut_locked_rejected=true");
        drop(niri);
        await_value(|| xserver.0.try_wait().unwrap());
        return;
    }
    let foot = Process(
        client(Path::new("foot"))
            .args(["-a", "keyveil-test"])
            .arg(env::current_exe().unwrap())
            .arg("--idle")
            .spawn()
            .unwrap(),
    );
    let focused = || {
        query("windows")
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["app_id"] == "keyveil-test" && v["is_focused"] == true)
    };
    await_value(|| focused().then_some(()));
    let layers = || query("layers").as_array().unwrap().len();
    assert_eq!(layers(), 0);
    fs::write(
        root.join("keyveil/config.toml"),
        "[overlay]\nfollow_active_output = true\nhide_on_fullscreen = true\n",
    )
    .unwrap();
    let mut cmd = client(preview);
    for key in ["LD_LIBRARY_PATH", "KEYVEIL_FONT", "KEYVEIL_CODE_FONT"] {
        if let Some(v) = env::var_os(key) {
            cmd.env(key, v);
        }
    }
    cmd.env("WAYLAND_DEBUG", "client").stderr(Stdio::piped());
    let mut panel = Process(cmd.args(["--overlay", "agent"]).spawn().unwrap());
    let err = panel.0.stderr.take().unwrap();
    let reader = thread::spawn(move || {
        BufReader::new(err)
            .lines()
            .map_while(Result::ok)
            .filter(|line| line.contains("wl_keyboard") && line.contains(".enter("))
            .count()
    });
    for (i, count) in [1, 0, 1, 0, 1].into_iter().enumerate() {
        if i != 0 {
            assert!(
                client(Path::new("niri"))
                    .args(["msg", "action", "fullscreen-window"])
                    .status()
                    .unwrap()
                    .success()
            );
        }
        await_value(|| {
            assert!(panel.0.try_wait().unwrap().is_none());
            (layers() == count).then_some(())
        });
        // A layer can appear in IPC before the compositor maps its first buffer.
        thread::sleep(Duration::from_millis(650));
        assert_eq!(layers(), count);
        assert!(focused(), "background lost focus after transition {i}");
        println!("layers={count} background_focused=true");
    }
    drop(panel);
    drop(foot);
    drop(niri);
    // Xvfb -terminate removes its socket when its last client disconnects.
    await_value(|| xserver.0.try_wait().unwrap());
    assert_eq!(reader.join().unwrap(), 0, "unexpected keyboard focus");
}
