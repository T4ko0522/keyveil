use super::*;
use keyveil_daemon::{Command, Event, Kind, read_frame};
use std::{
    io::{BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    thread,
};

type Peer = BufReader<UnixStream>;

#[test]
fn poisoned_delivery_is_cancelled_and_future_prompts_are_rejected() {
    let ui = RuneUi::new(PathBuf::new(), Theme::default(), Default::default());
    let (sent, delivered) = mpsc::channel();
    let (finished, observed) = mpsc::channel();
    let worker = thread::spawn(move || {
        let _ = finished.send(delivered.recv().is_ok());
    });
    *ui.pending.lock().unwrap() = Some(Receipt { sent, worker });
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _guard = ui.pending.lock().unwrap();
        panic!("interrupted delivery");
    }));
    ui.response_sent();
    assert!(!observed.recv_timeout(Duration::from_secs(1)).unwrap());
    assert!(
        ui.prompt(OverlayState::new(Scene::Secret), "test", || false)
            .is_none()
    );
    drop(ui);
}
fn peer(events: impl FnOnce(Peer) + Send + 'static) -> (tempfile::TempDir, thread::JoinHandle<()>) {
    let dir = tempfile::tempdir().unwrap();
    let socket = UnixListener::bind(dir.path().join("daemon.sock")).unwrap();
    let handle = thread::spawn(move || {
        let (stream, _) = socket.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        events(BufReader::new(stream));
    });
    (dir, handle)
}
fn command(peer: &mut Peer) -> Command {
    serde_json::from_slice(&read_frame(peer).unwrap()).unwrap()
}
fn reply(peer: &mut Peer, event: Event) {
    writeln!(peer.get_mut(), "{}", serde_json::to_string(&event).unwrap()).unwrap();
}

fn queued_interaction() -> (tempfile::TempDir, thread::JoinHandle<()>) {
    peer(|mut p| {
        let Command::Request {
            id,
            kind: Kind::Interaction,
            ..
        } = command(&mut p)
        else {
            panic!()
        };
        reply(&mut p, Event::Queued);
        assert!(matches!(command(&mut p), Command::Poll));
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::FinishInteraction { id: owner } if id == owner => break,
                Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                _ => panic!(),
            }
        }
        reply(&mut p, Event::Idle);
    })
}

fn continued_interaction() -> (tempfile::TempDir, thread::JoinHandle<()>) {
    peer(|mut p| {
        let Command::Request { id, .. } = command(&mut p) else {
            panic!()
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        let mut transferred = false;
        loop {
            match command(&mut p) {
                Command::ContinueNotification { id: owner } if owner == id => {
                    assert!(!transferred);
                    transferred = true;
                }
                Command::Poll => (),
                Command::Release { id: owner } if owner == id && transferred => break,
                _ => panic!(),
            }
            reply(&mut p, Event::Granted { id: id.clone() });
        }
        reply(&mut p, Event::Idle);
    })
}

#[test]
fn age_keeps_the_pin_panel_until_the_card_reports_completion() {
    let (dir, server) = continued_interaction();
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |mut state, _, signals, delivery| {
        let delivery = delivery.unwrap();
        assert_eq!(state.operation, Some(CredentialOperation::Age));
        state.secret.insert("dummy!");
        state.submit_credential();
        assert_eq!(state.scene, Scene::Running);
        assert!(signals.continue_notification());
        delivery.answer.send(state.take_answer().unwrap()).unwrap();
        delivery.sent.recv_timeout(Duration::from_secs(3)).unwrap();
        let Feedback::Age(control) = delivery.feedback else {
            panic!("PIN delivery alone must not acknowledge the card operation");
        };
        assert_eq!(status(&control), Status::Touch);
        assert_eq!(status(&control), Status::Completed);
        None
    };
    let (control, mut plugin) = UnixStream::pair().unwrap();
    let remaining = control.try_clone().unwrap();
    let pin = ui.age_pin(Prompt::default(), control).unwrap();
    pin.expose_secret(|value| assert!(value == "dummy!"));
    drop(pin);
    plugin.write_all(b"TS").unwrap();
    ui.response_sent();
    // The worker must consume both events before returning the display lease.
    assert_eq!(status(&remaining), Status::Waiting);
    server.join().unwrap();
}

#[test]
fn standalone_askpass_holds_the_panel_until_the_answer_is_written() {
    let (dir, server) = continued_interaction();
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |mut state, _, signals, delivery| {
        let delivery = delivery.unwrap();
        state.secret.insert("example");
        state.submit_credential();
        assert_eq!(state.scene, Scene::Running);
        assert!(signals.continue_notification());
        delivery.answer.send(state.take_answer().unwrap()).unwrap();
        delivery.sent.recv_timeout(Duration::from_secs(3)).unwrap();
        None
    };
    let mut output = Vec::new();
    askpass::run(None, "Password", &mut ui, &mut output).unwrap();
    assert_eq!(output, b"example\n");
    server.join().unwrap();
}

#[test]
fn queued_input_waits_for_grant_and_finishes_on_the_same_connection() {
    let (dir, server) = queued_interaction();
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |mut state, _, _, _| {
        assert_eq!(state.scene, Scene::Secret);
        assert_eq!(state.details, "SSH passphrase");
        state.secret.insert("dummy");
        state.submit_credential();
        state.take_answer()
    };
    let mut output = vec![];
    askpass::run(None, "SSH passphrase", &mut ui, &mut output).unwrap();
    server.join().unwrap();
    assert_eq!(output, b"dummy\n");
}

#[test]
fn wrong_grant_or_revoked_queue_never_opens_a_dialog() {
    for event in [Event::Idle, Event::Granted { id: "other".into() }] {
        let (dir, server) = peer(move |mut p| {
            assert!(matches!(command(&mut p), Command::Request { .. }));
            reply(&mut p, Event::Queued);
            assert!(matches!(command(&mut p), Command::Poll));
            reply(&mut p, event);
        });
        let mut ui = RuneUi::new(
            dir.path().join("daemon.sock"),
            Theme::default(),
            Default::default(),
        );
        ui.render = |_, _, _, _| panic!("unleased dialog");
        assert!(!askpass::Ui::confirm(&mut ui, "confirm"));
        server.join().unwrap();
    }
}

#[test]
fn pinentry_shows_the_attempt_notice_outside_the_description() {
    let (dir, server) = queued_interaction();
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |mut state, _, _, _| {
        assert_eq!(state.scene, Scene::Secret);
        assert_eq!(state.secret_label, "PIN");
        assert_eq!(state.details, "Try again\nPlease unlock the card");
        assert_eq!(state.pin_notice.as_deref(), Some("Remaining attempts: 2"));
        state.secret.insert("dummy");
        state.submit_credential();
        state.take_answer()
    };
    let mut out = Vec::new();
    pinentry::run(
        &b"SETDESC Please unlock the card%0A%0ARemaining attempts: 2\n\
           SETPROMPT PIN\nSETERROR Try again\nGETPIN\n"[..],
        &mut out,
        &mut ui,
        || None,
    )
    .unwrap();
    server.join().unwrap();
    assert_eq!(out, b"OK ready\nOK\nOK\nOK\nD dummy\nOK\n");
}

#[test]
fn disconnect_and_lock_discard_pending_pin() {
    for disconnect in [true, false] {
        let (dir, server) = peer(move |mut p| {
            let Command::Request { id, .. } = command(&mut p) else {
                panic!()
            };
            reply(&mut p, Event::Granted { id: id.clone() });
            assert!(matches!(command(&mut p), Command::Poll));
            if disconnect {
                return;
            }
            reply(&mut p, Event::Revoked { id: id.clone() });
            assert!(matches!(command(&mut p), Command::Release { id: owner } if owner == id));
            reply(&mut p, Event::Idle);
        });
        let mut ui = RuneUi::new(
            dir.path().join("daemon.sock"),
            Theme::default(),
            Default::default(),
        );
        ui.render = |state, _, revoked, _| {
            assert_eq!(state.scene, Scene::Secret);
            assert_eq!(state.details, "Sign");
            assert_eq!(state.secret_label, "PIN");
            let start = std::time::Instant::now();
            while !revoked.revoked.load(Ordering::Acquire) {
                assert!(start.elapsed() < Duration::from_secs(3));
                thread::sleep(Duration::from_millis(5));
            }
            Some(CredentialAnswer::Secret("discard".into()))
        };
        let mut out = vec![];
        pinentry::run(
            &b"SETDESC Sign\nSETPROMPT PIN\nGETPIN\n"[..],
            &mut out,
            &mut ui,
            || None,
        )
        .unwrap();
        server.join().unwrap();
        assert_eq!(out, b"OK ready\nOK\nOK\nERR 83886179 canceled\n");
    }
}

#[test]
fn loss_during_window_teardown_cannot_authorize_confirmation() {
    let (dir, server) = peer(|mut p| {
        let Command::Request { id, .. } = command(&mut p) else {
            panic!()
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                Command::FinishInteraction { id: owner } if owner == id => break,
                _ => panic!(),
            }
        }
        reply(&mut p, Event::Rejected);
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |state, _, _, _| {
        assert_eq!(state.scene, Scene::Confirm);
        Some(CredentialAnswer::Confirmed)
    };
    assert!(!pinentry::Ui::confirm(&mut ui, Prompt::default()));
    server.join().unwrap();
}

#[test]
fn submitted_answer_waits_for_exit_and_is_taken_once() {
    let mut state = OverlayState::new(Scene::Secret);
    state.secret.insert("dummy");
    state.submit_credential();
    assert!(matches!(
        completion(&mut state, false),
        DialogStatus::Pending
    ));
    state.theme.animation = false;
    assert!(matches!(
        completion(&mut state, false),
        DialogStatus::Finished(Some(CredentialAnswer::Secret(_)))
    ));
    assert!(matches!(
        completion(&mut state, false),
        DialogStatus::Finished(None)
    ));
}

#[test]
fn cancellation_waits_for_exit_but_revocation_discards_answer_immediately() {
    let mut state = OverlayState::new(Scene::Confirm);
    state.event(keyveil_overlay::Event::Close);
    assert!(matches!(
        completion(&mut state, false),
        DialogStatus::Pending
    ));
    state.theme.animation = false;
    assert!(matches!(
        completion(&mut state, false),
        DialogStatus::Finished(None)
    ));

    let mut state = OverlayState::new(Scene::Secret);
    state.secret.insert("dummy");
    state.submit_credential();
    assert!(matches!(
        completion(&mut state, true),
        DialogStatus::Finished(None)
    ));
    assert!(state.take_answer().is_none());
}

#[test]
fn pinentry_returns_the_secret_after_a_slow_frame_instead_of_canceling_getpin() {
    let (dir, server) = queued_interaction();
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |mut state, _, revoked, _| {
        let (_shutdown, stopped) = mpsc::channel();
        state.theme.animation = false;
        let mut first = true;
        monitor(&revoked.revoked, &stopped, |snapshot| {
            if first {
                first = false;
                snapshot.send(completion(&mut state, false)).unwrap();
                return;
            }
            state.secret.insert("dummy");
            state.submit_credential();
            let submitted = completion(&mut state, false);
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(450));
                let _ = snapshot.send(submitted);
            });
        })
    };
    let mut output = Vec::new();
    pinentry::run(&b"GETPIN\nBYE\n"[..], &mut output, &mut ui, || None).unwrap();
    server.join().unwrap();
    assert_eq!(output, b"OK ready\nD dummy\nOK\nOK\n");
}

#[test]
fn revocation_or_window_shutdown_stops_waiting_for_a_busy_renderer() {
    for revoke in [true, false] {
        let (done, result) = mpsc::channel();
        let worker = thread::spawn(move || {
            let (shutdown, stopped) = mpsc::channel();
            let mut shutdown = Some(shutdown);
            let revoked = std::sync::atomic::AtomicBool::new(false);
            let mut pending = None;
            let answer = monitor(&revoked, &stopped, |snapshot| {
                assert!(pending.replace(snapshot).is_none());
                if revoke {
                    revoked.store(true, Ordering::Release);
                } else {
                    drop(shutdown.take());
                }
            });
            assert!(answer.is_none());
            let late = DialogStatus::Finished(Some(CredentialAnswer::Confirmed));
            assert!(pending.unwrap().send(late).is_err());
            done.send(()).unwrap();
        });
        result.recv_timeout(Duration::from_secs(2)).unwrap();
        worker.join().unwrap();
    }
}

#[test]
fn signature_completion_auto_dismisses_without_secrets() {
    let (dir, server) = peer(|mut p| {
        let Command::Request {
            id,
            kind: Kind::Notification,
            ..
        } = command(&mut p)
        else {
            panic!("expected a noninteractive notification");
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::Release { id: owner } if owner == id => break,
                Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                _ => panic!(),
            }
        }
        reply(&mut p, Event::Idle);
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |mut state, _, _, _| {
        assert_eq!(state.scene, Scene::Success);
        assert!(state.heading.as_deref().unwrap().starts_with("GnuPG"));
        assert!(state.details.is_empty() && state.secret.is_empty());
        state.tick(0.);
        state.tick(1.5);
        assert!(ui::finished(&state));
        None
    };
    ui.operation_completed(CredentialOperation::Gpg);
    server.join().unwrap();
}

#[test]
fn signing_is_granted_before_the_pin_can_leave_the_dialog() {
    for grant in [true, false] {
        let (dir, server) = peer(move |mut p| {
            let Command::Request {
                id,
                kind: Kind::Interaction,
                ..
            } = command(&mut p)
            else {
                panic!()
            };
            reply(&mut p, Event::Granted { id: id.clone() });
            let mut changed = false;
            loop {
                let event = match command(&mut p) {
                    Command::Poll => Event::Granted { id: id.clone() },
                    Command::ContinueNotification { id: owner } if owner == id && !changed => {
                        changed = true;
                        if grant {
                            Event::Granted { id: id.clone() }
                        } else {
                            Event::Rejected
                        }
                    }
                    Command::Release { id: owner } if changed && owner == id => {
                        reply(&mut p, Event::Idle);
                        break;
                    }
                    _ => panic!(),
                };
                reply(&mut p, event);
            }
        });
        let (reader, writer) = std::io::pipe().unwrap();
        lease::interact(
            &dir.path().join("daemon.sock"),
            Duration::from_secs(2),
            writer.try_clone().unwrap(),
            |signals| {
                assert_eq!(signals.continue_notification(), grant);
                if grant {
                    use rustix::event::{PollFd, PollFlags, Timespec, poll};
                    use std::io::Read;
                    drop(writer);
                    let mut fds = [PollFd::new(&reader, PollFlags::IN)];
                    assert_eq!(poll(&mut fds, Some(&Timespec::default())).unwrap(), 1);
                    assert_eq!((&reader).read(&mut [0]).unwrap(), 0);
                }
                None::<()>
            },
        );
        server.join().unwrap();
    }
}

#[test]
fn confirmation_uses_originating_button_labels_without_adding_them_to_details() {
    let ui = RuneUi::new(PathBuf::new(), Theme::default(), Default::default());
    let state = ui.prepare(
        Scene::Confirm,
        "GnuPG",
        Prompt {
            description: "Allow use of this key?".into(),
            error: "Public warning".into(),
            label: "Test key".into(),
            ok: "Proceed".into(),
            cancel: "Stop".into(),
            ..Default::default()
        },
    );
    assert_eq!(state.confirm_label, "Proceed");
    assert_eq!(state.cancel_label, "Stop");
    assert_eq!(
        state.details,
        "Public warning\nAllow use of this key?\nTest key"
    );

    let state = ui.prepare(
        Scene::Confirm,
        "SSH",
        askpass_prompt("Allow use of test key?"),
    );
    assert!(state.confirm_label.is_empty() && state.cancel_label.is_empty());
    assert_eq!(state.details, "Allow use of test key?");
}

#[test]
fn losing_the_response_reader_revokes_input_even_with_a_live_daemon() {
    let (dir, server) = peer(|mut p| {
        let Command::Request { id, .. } = command(&mut p) else {
            panic!()
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                Command::Release { id: owner } if owner == id => break,
                _ => panic!("unexpected command after disconnect"),
            }
        }
        reply(&mut p, Event::Idle);
    });
    let (reader, writer) = std::io::pipe().unwrap();
    let answer = lease::interact(
        &dir.path().join("daemon.sock"),
        Duration::from_secs(3),
        writer,
        |signals| {
            drop(reader);
            let start = std::time::Instant::now();
            while !signals.revoked.load(Ordering::Acquire) {
                assert!(start.elapsed() < Duration::from_secs(1));
                thread::sleep(Duration::from_millis(5));
            }
            Some(CredentialAnswer::Secret("discard".into()))
        },
    );
    assert!(answer.is_none());
    server.join().unwrap();
}

#[test]
fn desktop_askpass_identifies_the_caller_and_returns_only_the_answer() {
    const USERNAME: &str = "Username for 'https://example.org': ";
    const PASSWORD: &str = "Password: ";
    for (source, prompt) in [
        (askpass::Source::Git, USERNAME),
        (askpass::Source::Sudo, PASSWORD),
    ] {
        let (dir, server) = queued_interaction();
        let mut ui = RuneUi::new(
            dir.path().join("daemon.sock"),
            Theme::default(),
            Default::default(),
        );
        ui.render = |mut state, _, _, _| {
            assert_eq!(state.scene, Scene::Secret);
            let heading = state.heading.as_deref().unwrap();
            match state.details.as_str() {
                USERNAME => assert!(heading.starts_with("Git · ")),
                PASSWORD => assert!(heading.starts_with("sudo · ")),
                _ => panic!("unexpected prompt"),
            }
            state.secret.insert("dummy");
            state.submit_credential();
            state.take_answer()
        };
        let mut output = vec![];
        askpass::respond(ui.askpass_input(source, prompt).unwrap(), &mut output).unwrap();
        server.join().unwrap();
        assert_eq!(output, b"dummy\n");
    }
}

#[test]
fn agent_cancellation_during_finish_discards_the_answer() {
    let (cancel, cancelled) = mpsc::channel();
    let (dir, server) = peer(move |mut p| {
        let Command::Request { id, .. } = command(&mut p) else {
            panic!()
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                Command::FinishInteraction { .. } => break,
                _ => panic!(),
            }
        }
        cancel.send(()).unwrap();
        reply(&mut p, Event::Idle);
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |state, _, _, _| {
        assert!(state.heading.unwrap().starts_with("systemd · "));
        assert_eq!(state.details, "Unlock");
        Some(CredentialAnswer::Secret("discard".into()))
    };
    assert!(
        ui.agent_input("systemd", "Unlock", move || cancelled.try_recv().is_ok())
            .is_none()
    );
    server.join().unwrap();
}

#[test]
fn agent_disconnection_while_queued_prevents_display() {
    let (cancel, cancelled) = mpsc::channel::<()>();
    let (dir, server) = peer(move |mut p| {
        assert!(matches!(command(&mut p), Command::Request { .. }));
        drop(cancel);
        reply(&mut p, Event::Queued);
        assert_eq!(
            read_frame(&mut p).unwrap_err().kind(),
            std::io::ErrorKind::UnexpectedEof
        );
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |_, _, _, _| panic!("request was withdrawn");
    assert!(!ui.agent_confirm("Polkit", "Authorize", move || !matches!(
        cancelled.try_recv(),
        Err(mpsc::TryRecvError::Empty)
    )));
    server.join().unwrap();
}

#[test]
fn shared_agent_cancellation_prevents_confirmation() {
    let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let worker = stop.clone();
    let (dir, server) = peer(move |mut p| {
        let Command::Request { id, .. } = command(&mut p) else {
            panic!()
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        assert!(matches!(command(&mut p), Command::Poll));
        worker.store(true, Ordering::Release);
        reply(&mut p, Event::Granted { id });
        assert!(matches!(command(&mut p), Command::Release { .. }));
        reply(&mut p, Event::Idle);
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |_, _, signals, _| {
        let start = std::time::Instant::now();
        while !signals.revoked.load(Ordering::Acquire) {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        Some(CredentialAnswer::Confirmed)
    };
    assert!(!ui.agent_confirm("Polkit", "Authorize", || stop.load(Ordering::Acquire)));
    server.join().unwrap();
}

#[test]
fn plugin_touch_uses_its_source_and_ends_when_cancelled() {
    let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = ended.clone();
    let (dir, server) = peer(move |mut p| {
        let Command::Request {
            id,
            kind: Kind::Touch,
            ..
        } = command(&mut p)
        else {
            panic!("expected touch notification");
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::Poll => {
                    flag.store(true, Ordering::Release);
                    reply(&mut p, Event::Granted { id: id.clone() });
                }
                Command::Release { id: owner } if owner == id => break,
                _ => panic!("notification cannot submit an answer"),
            }
        }
        reply(&mut p, Event::Idle);
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |state, _, signals, _| {
        assert_eq!(state.scene, Scene::Touch);
        assert_eq!(
            state.heading.as_deref(),
            Some(if state.japanese {
                "age · キーにタッチ"
            } else {
                "age · Touch your security key"
            })
        );
        assert!(state.details.is_empty());
        assert!(state.secret.is_empty());
        assert_eq!(state.touch, keyveil_overlay::Touch::Waiting);
        let start = std::time::Instant::now();
        while !signals.revoked.load(Ordering::Acquire) {
            assert!(start.elapsed() < Duration::from_secs(2));
            thread::sleep(Duration::from_millis(5));
        }
        None
    };
    ui.touch_notification("age", || ended.load(Ordering::Acquire));
    server.join().unwrap();
}

#[test]
fn ssh_touch_is_a_notification_without_key_context_or_answer() {
    let (dir, server) = peer(|mut p| {
        let Command::Request {
            id,
            kind: Kind::Touch,
            ..
        } = command(&mut p)
        else {
            panic!("expected touch notification");
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                Command::Release { id: owner } if owner == id => break,
                _ => panic!("notification cannot submit an answer"),
            }
        }
        reply(&mut p, Event::Idle);
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |state, _, _, _| {
        assert_eq!(state.scene, Scene::Touch);
        assert!(state.heading.unwrap().starts_with("SSH · "));
        assert!(state.details.is_empty());
        assert!(state.secret.is_empty());
        assert_eq!(state.touch, keyveil_overlay::Touch::Waiting);
        None
    };
    ui.ssh_notification(
        "Confirm user presence for key ED25519-SK SHA256:private-canary\nprivate-host",
        || false,
    );
    server.join().unwrap();
}

#[test]
fn ended_ssh_notification_is_discarded_while_queued() {
    let ended = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = ended.clone();
    let (dir, server) = peer(move |mut p| {
        assert!(matches!(
            command(&mut p),
            Command::Request {
                kind: Kind::Touch,
                ..
            }
        ));
        flag.store(true, Ordering::Release);
        reply(&mut p, Event::Queued);
        assert!(keyveil_daemon::read_frame(&mut p).is_err());
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |_, _, _, _| panic!("ended touch must not be replayed");
    ui.ssh_notification(
        "Confirm user presence for key ED25519-SK SHA256:dummy",
        || ended.load(Ordering::Acquire),
    );
    server.join().unwrap();
}

#[test]
fn other_ssh_notifications_do_not_claim_a_touch() {
    let (dir, server) = peer(|mut p| {
        let Command::Request {
            id,
            kind: Kind::Notification,
            ..
        } = command(&mut p)
        else {
            panic!("expected informational notification");
        };
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                Command::Release { id: owner } if owner == id => break,
                _ => panic!(),
            }
        }
        reply(&mut p, Event::Idle);
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |state, _, _, _| {
        assert_ne!(state.scene, Scene::Touch);
        assert_eq!(state.details, "Information");
        None
    };
    ui.ssh_notification("Information", || false);
    server.join().unwrap();
}

#[test]
fn password_feedback_reaches_the_dialog_without_changing_secret_ownership() {
    for feedback in [
        PasswordFeedback::Masked,
        PasswordFeedback::Echo,
        PasswordFeedback::Silent,
    ] {
        let (dir, server) = queued_interaction();
        let mut ui = RuneUi::new(
            dir.path().join("daemon.sock"),
            Theme::default(),
            Default::default(),
        );
        ui.render = |mut state, _, _, _| {
            assert_eq!(
                state.secret.is_revealed(),
                state.password_feedback == PasswordFeedback::Echo
            );
            state.secret.insert("fixture");
            state.submit_credential();
            state.take_answer()
        };
        let PasswordAnswer::Secret(answer) = ui
            .password_input("systemd", "Unlock", feedback, || false)
            .unwrap()
        else {
            panic!("expected secret")
        };
        assert!(answer.expose_secret(|value| value == "fixture"));
        server.join().unwrap();
    }
}

#[test]
fn password_dialog_distinguishes_user_cancellation_from_revocation() {
    for user_cancel in [true, false] {
        let (dir, server) = peer(move |mut p| {
            let Command::Request { id, .. } = command(&mut p) else {
                panic!("expected request")
            };
            reply(&mut p, Event::Granted { id: id.clone() });
            loop {
                match command(&mut p) {
                    Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                    Command::FinishInteraction { .. } => {
                        assert!(user_cancel);
                        break;
                    }
                    Command::Release { .. } => {
                        assert!(!user_cancel);
                        break;
                    }
                    _ => panic!("unexpected command"),
                }
            }
            reply(&mut p, Event::Idle);
        });
        let mut ui = RuneUi::new(
            dir.path().join("daemon.sock"),
            Theme::default(),
            Default::default(),
        );
        ui.render = if user_cancel {
            |mut state, _, _, _| {
                state.cancel_credential();
                state.take_answer()
            }
        } else {
            |mut state, _, _, _| {
                state.event(keyveil_overlay::Event::Close);
                state.take_answer()
            }
        };
        let answer = ui.password_input("systemd", "Unlock", PasswordFeedback::Silent, || false);
        assert_eq!(
            matches!(answer, Some(PasswordAnswer::Cancelled)),
            user_cancel
        );
        assert_eq!(answer.is_none(), !user_cancel);
        server.join().unwrap();
    }
}

#[test]
fn agent_pin_stops_before_the_last_attempt_and_never_returns_a_secret() {
    for attempts in [Attempts::Last, Attempts::Locked] {
        let (dir, server) = queued_interaction();
        let mut ui = RuneUi::new(
            dir.path().join("daemon.sock"),
            Theme::default(),
            Default::default(),
        );
        ui.render = |state, _, _, _| {
            assert_eq!(state.scene, Scene::Error);
            assert!(state.heading.unwrap().starts_with("PIV · "));
            Some(CredentialAnswer::Secret("discard".into()))
        };
        let prompt = Prompt {
            attempts,
            ..Prompt::default()
        };
        assert!(ui.agent_pin("PIV", prompt, || false).is_none());
        server.join().unwrap();
    }
}

#[test]
fn failed_signing_drops_queued_touch_before_a_grant() {
    let (signer, panel) = UnixStream::pair().unwrap();
    panel.set_nonblocking(true).unwrap();
    let (dir, server) = peer(move |mut p| {
        assert!(matches!(
            command(&mut p),
            Command::Request {
                kind: Kind::Touch,
                ..
            }
        ));
        drop(signer);
        reply(&mut p, Event::Queued);
        assert!(
            read_frame(&mut p).is_err(),
            "a failed signature must leave the queue"
        );
    });
    let ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.signing_touch(CredentialOperation::SshSign, panel);
    server.join().unwrap();
}

#[test]
fn card_completion_while_queued_is_not_replayed() {
    for age in [true, false] {
        let (mut card, stream) = UnixStream::pair().unwrap();
        stream.set_nonblocking(true).unwrap();
        let (dir, server) = peer(move |mut p| {
            assert!(matches!(
                command(&mut p),
                Command::Request {
                    kind: Kind::Touch,
                    ..
                }
            ));
            card.write_all(if age { b"TS" } else { b"S" }).unwrap();
            reply(&mut p, Event::Queued);
            assert!(read_frame(&mut p).is_err());
        });
        let mut ui = RuneUi::new(
            dir.path().join("daemon.sock"),
            Theme::default(),
            Default::default(),
        );
        ui.render = |_, _, _, _| panic!("stale touch");
        if age {
            ui.signing_touch(CredentialOperation::Age, stream);
        } else {
            ui.card_touch("pkcs11-tool", stream);
        }
        server.join().unwrap();
    }
}

#[test]
fn queued_signing_keeps_success_after_the_signer_exits() {
    let (mut signer, panel) = UnixStream::pair().unwrap();
    panel.set_nonblocking(true).unwrap();
    let (dir, server) = peer(move |mut p| {
        let Command::Request {
            kind: Kind::Touch,
            id,
            ..
        } = command(&mut p)
        else {
            panic!()
        };
        signer.write_all(b"S").unwrap();
        drop(signer);
        reply(&mut p, Event::Queued);
        assert!(matches!(command(&mut p), Command::Poll));
        reply(&mut p, Event::Granted { id: id.clone() });
        loop {
            match command(&mut p) {
                Command::Poll => reply(&mut p, Event::Granted { id: id.clone() }),
                Command::Release { id: owner } if owner == id => break,
                _ => panic!(),
            }
        }
        reply(&mut p, Event::Idle);
    });
    let mut ui = RuneUi::new(
        dir.path().join("daemon.sock"),
        Theme::default(),
        Default::default(),
    );
    ui.render = |state, _, _, _| {
        assert_eq!(state.scene, Scene::Success);
        assert_eq!(state.operation, Some(CredentialOperation::Gpg));
        None
    };
    ui.signing_touch(CredentialOperation::Gpg, panel);
    server.join().unwrap();
}
