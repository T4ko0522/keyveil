use super::*;

#[test]
fn only_expected_response_is_accepted() {
    assert!(matches_answer(b"b\n", b"b"));
    assert!(!matches_answer(b"ab\n", b"b"));
    assert!(!matches_answer(b"b\nb\n", b"b"));
}

fn matches_answer(output: &[u8], expected: &[u8]) -> bool {
    output.strip_suffix(b"\n") == Some(expected)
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
    msg: impl Fn(&str),
) {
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
    let offset = output_x(&client);
    let move_to = |x: i64, y: i64| msg(&format!("seat seat0 cursor set {} {y}", offset + x));
    let click = |x, y| {
        move_to(x, y);
        thread::sleep(Duration::from_millis(80));
        msg("seat seat0 cursor press button1");
        msg("seat seat0 cursor release button1");
        thread::sleep(Duration::from_millis(180));
    };
    askpass
        .arg("Fixture")
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let input = || {
        capture(&client, |pixels| {
            let rows = pixels.as_chunks::<3>().0.as_chunks::<1280>().0;
            let lit = |lines: std::ops::Range<usize>| {
                rows[lines]
                    .iter()
                    .flat_map(|r| &r[358..680])
                    .filter(|p| p[0] > 170)
                    .count()
            };
            (lit(170..205), lit(222..249))
        })
    };
    #[derive(Debug, Clone, Copy)]
    enum Round {
        CopyCut,
        Replace,
        Collapse,
        Revoke,
        Next,
    }
    for round in [
        Round::CopyCut,
        Round::Replace,
        Round::Collapse,
        Round::Revoke,
        Round::Next,
    ] {
        let mut dialog = Process(askpass.spawn().unwrap());
        let empty = await_value(|| {
            assert!(
                dialog.0.try_wait().unwrap().is_none(),
                "dialog exited before input"
            );
            let (field, label) = input();
            (label > 30).then_some(field)
        });
        click(460, 188);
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
                click(460, 188);
                key(48, false);
                Some(b"b".as_slice())
            }
            Round::Revoke => None,
            Round::Next => {
                key(48, false);
                Some(b"b".as_slice())
            }
        };
        if expected.is_some() {
            key(28, false);
        } else {
            session.revoke();
        }
        let status = await_value(|| dialog.0.try_wait().unwrap());
        let mut output = Vec::new();
        dialog
            .0
            .stdout
            .take()
            .unwrap()
            .read_to_end(&mut output)
            .unwrap();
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
        check();
        session.verify_return(&client);
        await_value(|| (input().1 < 10).then_some(()));
        println!("round={round:?} selections_unchanged=true response_verified=true");
    }
}
