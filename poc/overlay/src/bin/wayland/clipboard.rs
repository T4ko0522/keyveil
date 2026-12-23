use super::*;
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

#[derive(Default)]
struct Protocol {
    regions: BTreeMap<String, Vec<[i32; 4]>>,
    surfaces: BTreeMap<String, Surface>,
    pointer_enters: usize,
    buttons: usize,
    keyboard_enters: usize,
}
#[derive(Default)]
struct Surface {
    region: Vec<[i32; 4]>,
    buffer: bool,
    first: Option<Vec<[i32; 4]>>,
}
fn object(text: &str) -> String {
    text.split_whitespace().last().unwrap_or("").to_owned()
}
impl Protocol {
    fn observe(&mut self, line: &str) {
        if line.contains("wl_pointer") && line.contains(".enter(") {
            self.pointer_enters += 1;
        }
        if line.contains("wl_pointer") && line.contains(".button(") {
            self.buttons += 1;
        }
        if line.contains("wl_keyboard") && line.contains(".enter(") {
            self.keyboard_enters += 1;
        }
        let Some((head, args)) = line.split_once('(') else {
            return;
        };
        if head.ends_with(".create_region") {
            let id = args
                .trim_end_matches(')')
                .strip_prefix("new id ")
                .unwrap_or(args);
            self.regions.insert(id.to_owned(), Vec::new());
        }
        let Some((name, method)) = head.rsplit_once('.') else {
            return;
        };
        let name = object(name);
        if name.starts_with("wl_region") && method == "add" {
            if let Some(rect) = region(line) {
                self.regions.entry(name).or_default().push(rect);
            }
        } else if name.starts_with("wl_surface") {
            let surface = self.surfaces.entry(name).or_default();
            match method {
                "set_input_region" => {
                    surface.region = self
                        .regions
                        .get(args.trim_end_matches(')'))
                        .cloned()
                        .unwrap_or_default()
                }
                "attach" if !args.starts_with("nil") && !args.starts_with("null") => {
                    surface.buffer = true
                }
                "commit" if surface.buffer && surface.first.is_none() => {
                    surface.first = Some(surface.region.clone())
                }
                _ => (),
            }
        }
    }
    fn report(&self) {
        let mapped: Vec<_> = self
            .surfaces
            .values()
            .filter_map(|s| s.first.as_ref())
            .collect();
        // The primary layer is centered with x = 318 at the default width.
        let contains = |rect: &&[i32; 4]| {
            let [x, y, w, h] = **rect;
            (x..x + w).contains(&142) && (y..y + h).contains(&(FIELD_Y as i32))
        };
        println!(
            "pointer_enters={} buttons={} keyboard_enters={} first_buffers={} first_nonempty_regions={} first_region_contains_click={} current_region_contains_click={}",
            self.pointer_enters,
            self.buttons,
            self.keyboard_enters,
            mapped.len(),
            mapped.iter().filter(|r| !r.is_empty()).count(),
            mapped.iter().any(|r| r.iter().any(|rect| contains(&rect))),
            self.surfaces
                .values()
                .any(|s| s.region.iter().any(|rect| contains(&rect)))
        );
    }
}

#[test]
fn only_expected_response_is_accepted() {
    assert!(matches_answer(b"b\n", b"b"));
    assert!(!matches_answer(b"ab\n", b"b"));
    assert!(!matches_answer(b"b\nb\n", b"b"));
}

fn matches_answer(output: &[u8], expected: &[u8]) -> bool {
    output.strip_suffix(b"\n") == Some(expected)
}

#[test]
fn first_buffer_records_region_applied_before_its_commit() {
    let mut trace = Protocol::default();
    for line in [
        " -> wl_surface#9.set_input_region(wl_region#8)",
        " -> wl_surface#9.commit()",
        " -> wl_region#10.add(20, 72, 564, 44)",
        " -> wl_surface#9.set_input_region(wl_region#10)",
        " -> wl_surface#9.attach(wl_buffer#11, 0, 0)",
        " -> wl_surface#9.commit()",
        " -> wl_surface#9.set_input_region(wl_region#8)",
        " -> wl_surface#9.commit()",
    ] {
        trace.observe(line);
    }
    assert_eq!(
        trace.surfaces["wl_surface#9"].first,
        Some(vec![[20, 72, 564, 44]])
    );
    assert!(trace.surfaces["wl_surface#9"].region.is_empty());
}

// Each selection must stay owned by the original process, including after
// AskPass closes. Only the disposable compositor socket is passed to clients.
struct Selection {
    primary: bool,
    owner: Process,
}
impl Selection {
    fn start(primary: bool, client: &impl Fn(&Path) -> Command) -> Self {
        let mut command = client(Path::new("wl-copy"));
        if primary {
            command.arg("--primary");
        }
        let owner = Process(
            command
                .args(["--foreground", "keyveil-placeholder"])
                .spawn()
                .unwrap(),
        );
        let mut selection = Self { primary, owner };
        await_value(|| selection.unchanged(client).then_some(()));
        selection
    }
    fn unchanged(&mut self, client: &impl Fn(&Path) -> Command) -> bool {
        assert!(
            self.owner.0.try_wait().unwrap().is_none(),
            "selection owner replaced"
        );
        let mut command = client(Path::new("wl-paste"));
        if self.primary {
            command.arg("--primary");
        }
        let result = command
            .arg("--no-newline")
            .stderr(Stdio::null())
            .stdout(Stdio::piped())
            .output()
            .unwrap();
        result.status.success() && result.stdout == b"keyveil-placeholder"
    }
}

pub(super) fn exercise(
    root: &Path,
    socket: &Path,
    mut askpass: Command,
    client: impl Fn(&Path) -> Command,
    desktop: impl Desktop,
    trace: click::Trace,
) {
    let password_only = env::args().nth(4).as_deref() == Some("--password-only");
    if password_only {
        assert!(
            fs::read_dir("/sys").unwrap().next().is_none(),
            "password-only probe requires an empty /sys mount"
        );
    }
    let pinentry = Path::new(askpass.get_program()).file_name().unwrap() == "keyveil-pinentry";
    let (conn, kb) = keyboard(socket, root);
    let session = focus::Fixture::start(root, &askpass, &client, false);
    let mut selections = [
        Selection::start(false, &client),
        Selection::start(true, &client),
    ];
    let mut check = || {
        assert!(
            selections.iter_mut().all(|s| s.unchanged(&client)),
            "private selection changed"
        )
    };
    let start = Instant::now();
    let now = || start.elapsed().as_millis() as u32;
    let key = |code, ctrl| {
        if ctrl {
            kb.key(now(), 29, 1);
            kb.modifiers(4, 0, 0, 0);
        }
        kb.key(now(), code, 1);
        kb.key(now(), code, 0);
        if ctrl {
            kb.modifiers(0, 0, 0, 0);
            kb.key(now(), 29, 0);
        }
        conn.roundtrip().unwrap();
        thread::sleep(Duration::from_millis(70));
    };
    let move_to = |x, y| desktop.move_to(x, y);
    let click = |x, y| {
        move_to(x, y);
        thread::sleep(Duration::from_millis(80));
        desktop.click();
        thread::sleep(Duration::from_millis(180));
    };
    askpass.stdout(Stdio::piped()).stderr(Stdio::null());
    if pinentry {
        askpass.stdin(Stdio::piped());
    } else {
        askpass.arg("Fixture");
    }
    let input = || askpass_frame(&client, &desktop);
    #[derive(Debug, Clone, Copy)]
    enum Round {
        CopyCut,
        Replace,
        Collapse,
        Escape,
        Expire,
        Revoke,
        Next,
    }
    let stationary = env::args().nth(3).as_deref() == Some("--stationary");
    if stationary {
        askpass
            .env("WAYLAND_DEBUG", "client")
            .stderr(Stdio::piped());
    }
    let mut missed_click = false;
    let lifecycle = env::args().nth(4).as_deref() == Some("--lifecycle");
    let rounds = if password_only {
        &[Round::Escape, Round::Next, Round::Revoke, Round::Next][..]
    } else if lifecycle {
        &[Round::Escape, Round::Expire, Round::Next][..]
    } else {
        &[
            Round::CopyCut,
            Round::Replace,
            Round::Collapse,
            Round::Revoke,
            Round::Next,
        ][..]
    };
    for &round in rounds {
        if !stationary {
            move_to(50, 500);
        }
        let mut dialog = Process(askpass.spawn().unwrap());
        if pinentry {
            dialog
                .0
                .stdin
                .take()
                .unwrap()
                .write_all(b"SETDESC Fixture\nGETPIN\nBYE\n")
                .unwrap();
        }
        let protocol = Arc::new(Mutex::new(Protocol::default()));
        let reader = dialog.0.stderr.take().map(|stderr| {
            let protocol = protocol.clone();
            thread::spawn(move || {
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    protocol.lock().unwrap().observe(&line);
                }
            })
        });
        let empty = await_value(|| {
            assert!(
                dialog.0.try_wait().unwrap().is_none(),
                "dialog exited before input"
            );
            let (field, label, _) = input();
            (label > 30).then_some(field)
        });
        if stationary && matches!(round, Round::Replace) {
            let before = trace.background_keys();
            key(42, false);
            assert!(
                trace.background_keys() > before,
                "mapping took keyboard focus"
            );
            desktop.click();
            thread::sleep(Duration::from_millis(180));
        } else {
            click(460, FIELD_Y);
        }
        if stationary {
            protocol.lock().unwrap().report();
        }
        if stationary && matches!(round, Round::Replace) {
            // Probe the input destination using only Shift, then explicitly request focus.
            let before = trace.background_keys();
            key(42, false);
            missed_click = trace.background_keys() > before;
            println!("stationary_click_background={missed_click}");
            if missed_click {
                session.focus(&client);
            }
            await_value(|| (input().0 > empty + 10).then_some(()));
            let before = trace.background_keys();
            key(42, false);
            assert_eq!(before, trace.background_keys());
        }
        if !matches!(round, Round::Next) {
            for _ in 0..5 {
                key(30, false);
            }
            await_value(|| (input().0 > empty + 20).then_some(()));
        }
        let expected = match round {
            Round::CopyCut => {
                for code in [46, 45] {
                    // Ctrl+C, Ctrl+X
                    key(30, true);
                    check();
                    key(code, true);
                    check();
                }
                Some(b"aaaaa".as_slice())
            }
            Round::Replace => {
                // Positive control: Ctrl+A actually selects the whole field.
                key(30, true);
                key(48, false);
                Some(b"b".as_slice())
            }
            Round::Collapse => {
                click(862, 20);
                move_to(50, 500);
                await_value(|| (input().1 < 10).then_some(()));
                thread::sleep(Duration::from_millis(450));
                move_to(640, 20);
                await_value(|| (input().1 > 30).then_some(()));
                click(862, 20);
                click(460, FIELD_Y);
                key(48, false);
                Some(b"b".as_slice())
            }
            Round::Revoke | Round::Escape | Round::Expire => None,
            Round::Next => {
                key(48, false);
                Some(b"b".as_slice())
            }
        };
        if expected.is_some() {
            key(28, false);
        } else {
            match round {
                Round::Escape => key(1, false),
                Round::Expire => {
                    let started = Instant::now();
                    while dialog.0.try_wait().unwrap().is_none() {
                        assert!(started.elapsed() < Duration::from_secs(125));
                        thread::sleep(Duration::from_millis(100));
                    }
                    assert!(started.elapsed() >= Duration::from_secs(110));
                }
                _ => session.revoke(),
            }
        }
        let status = await_value(|| dialog.0.try_wait().unwrap());
        if let Some(reader) = reader {
            reader.join().unwrap();
        }
        let mut output = Vec::new();
        dialog
            .0
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut output)
            .unwrap();
        if pinentry {
            assert!(status.success());
            let result = match expected {
                Some(text) => format!(
                    "OK ready\nOK\nD {}\nOK\nOK\n",
                    std::str::from_utf8(text).unwrap()
                ),
                None => "OK ready\nOK\nERR 83886179 canceled\nOK\n".into(),
            };
            assert_eq!(output, result.as_bytes());
        } else {
            match expected {
                Some(text) => assert!(
                    status.success() && matches_answer(&output, text),
                    "unexpected response in round {round:?}"
                ),
                None => assert!(
                    status.code() == Some(1) && output.is_empty(),
                    "revoked response"
                ),
            }
        }
        check();
        session.verify_return(&client);
        await_value(|| (input().1 < 10).then_some(()));
        println!("round={round:?} selections_unchanged=true response_verified=true");
        if stationary && matches!(round, Round::Replace) {
            assert!(
                !missed_click,
                "same-position click left input with the background (#40)"
            );
            break;
        }
    }
}
