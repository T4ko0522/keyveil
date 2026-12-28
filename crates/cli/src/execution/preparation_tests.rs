use super::*;
use std::io::{Read, Write};

fn execution() -> Execution {
    let invocation = Invocation::parse(
        &[
            "--impact".to_owned(),
            "test".to_owned(),
            "--".to_owned(),
            std::env::current_exe()
                .unwrap()
                .to_str()
                .unwrap()
                .to_owned(),
        ],
        std::env::current_dir().unwrap(),
    )
    .unwrap();
    let mut execution = Execution::new(invocation, false);
    execution.bind("request", u64::MAX).unwrap();
    let origin = Instant::now();
    execution.presented(origin, origin).unwrap();
    execution
}

#[test]
fn prepared_child_requires_commit_and_launch_is_sent_once() {
    let root = tempfile::tempdir().unwrap();
    let (child, mut peer) = crate::sudo::tests::fixture(&root.path().join("group"));
    let mut execution = execution();
    execution.startup = Startup::Prepared(child);
    assert!(!execution.launched());
    assert_eq!(execution.launch(), Err(Reason::Unavailable));
    let mut state = OverlayState::new(Scene::Agent);
    let permit = state.launch_permit();
    assert_eq!(execution.commit(0, |_| Ok(permit.commit())), Ok(true));
    assert_eq!(
        execution.commit(0, |_| Ok(permit.commit())),
        Err(Reason::Unavailable)
    );
    assert!(!execution.launched());
    peer.write_all(b"S").unwrap();
    peer.write_all(&std::process::id().to_ne_bytes()).unwrap();
    execution.launch().unwrap();
    assert!(execution.launched());
    assert_eq!(execution.launch(), Err(Reason::Unavailable));
    let mut command = [0];
    peer.read_exact(&mut command).unwrap();
    assert_eq!(command, *b"L");
    peer.set_nonblocking(true).unwrap();
    assert_eq!(
        peer.read(&mut command).unwrap_err().kind(),
        std::io::ErrorKind::WouldBlock
    );
    std::fs::write(root.path().join("group/cgroup.events"), b"populated 0\n").unwrap();
    execution.stop(Reason::User);
}

#[test]
fn pending_preparation_can_be_held_and_its_completion_is_collected_once() {
    let root = tempfile::tempdir().unwrap();
    let (child, mut peer) = crate::sudo::tests::fixture(&root.path().join("group"));
    let (release, pending) = std::sync::mpsc::channel();
    let mut execution = execution();
    execution.startup = Startup::Preparing(
        Preparation::start(move || {
            pending.recv().unwrap();
            Ok(child)
        })
        .unwrap(),
    );
    assert!(execution.poll_prepared().is_none());
    assert!(!execution.launched());
    assert!(!execution.ready(0));
    assert_eq!(execution.prepare("request", 0, 0), Err(Reason::Unavailable));
    execution.hold(0);
    release.send(()).unwrap();
    let limit = Instant::now() + std::time::Duration::from_secs(5);
    loop {
        if let Some(result) = execution.poll_prepared() {
            assert_eq!(result, Ok(()));
            break;
        }
        assert!(Instant::now() < limit);
        std::thread::yield_now();
    }
    assert!(execution.poll_prepared().is_none());
    assert!(!execution.launched());
    assert!(execution.needs_presentation());
    let mut state = OverlayState::new(Scene::Agent);
    let permit = state.launch_permit();
    assert_eq!(
        execution.commit(0, |_| Ok(permit.commit())),
        Err(Reason::Unavailable)
    );
    assert!(permit.commit());
    peer.write_all(b"H").unwrap();
    execution.suspend().unwrap();
    assert_eq!(execution.suspend(), Err(Reason::Unavailable));
    let mut command = [0];
    peer.read_exact(&mut command).unwrap();
    assert_eq!(command, *b"H");
    assert_eq!(peer.read(&mut command).unwrap(), 0);
    assert!(root.path().join("request.permit").exists());
}

#[test]
fn cancellation_collects_a_late_preparation_without_launch_or_grant_revocation() {
    let root = tempfile::tempdir().unwrap();
    let (child, mut peer) = crate::sudo::tests::fixture(&root.path().join("group"));
    let (release, pending) = std::sync::mpsc::channel();
    let mut execution = execution();
    execution.startup = Startup::Preparing(
        Preparation::start(move || {
            pending.recv().unwrap();
            Ok(child)
        })
        .unwrap(),
    );
    let (completed, report) = std::sync::mpsc::channel();
    let stopper = std::thread::spawn(move || {
        completed.send(execution.stop(Reason::User)).unwrap();
    });
    assert!(matches!(
        report.recv_timeout(std::time::Duration::from_millis(20)),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout)
    ));
    release.send(()).unwrap();
    let report = report
        .recv_timeout(std::time::Duration::from_secs(5))
        .unwrap();
    stopper.join().unwrap();
    assert_eq!(report.result, Outcome::Cancelled);
    assert!(report.stopped);
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    assert!(root.path().join("request.permit").exists());
}

#[test]
fn invalidated_permit_holds_prepared_child_without_sending_launch() {
    let root = tempfile::tempdir().unwrap();
    let (child, mut peer) = crate::sudo::tests::fixture(&root.path().join("group"));
    let mut execution = execution();
    execution.startup = Startup::Prepared(child);
    let mut state = OverlayState::new(Scene::Agent);
    let permit = state.launch_permit();
    state.event(keyveil_overlay::Event::Close);
    assert_eq!(execution.commit(0, |_| Ok(permit.commit())), Ok(false));
    assert_eq!(execution.launch(), Err(Reason::Unavailable));
    assert!(execution.needs_presentation());
    peer.write_all(b"H").unwrap();
    execution.suspend().unwrap();
    let mut command = [0];
    peer.read_exact(&mut command).unwrap();
    assert_eq!(command, *b"H");
    assert_eq!(peer.read(&mut command).unwrap(), 0);
}

#[test]
fn unconfirmed_hold_rejects_the_prepared_attempt() {
    let root = tempfile::tempdir().unwrap();
    let (child, mut peer) = crate::sudo::tests::fixture(&root.path().join("group"));
    let mut execution = execution();
    execution.startup = Startup::Prepared(child);
    peer.write_all(b"X").unwrap();
    assert_eq!(execution.suspend(), Err(Reason::Unavailable));
    assert_eq!(execution.launch(), Err(Reason::Unavailable));
    assert!(!execution.launched());
    let report = execution.stop(Reason::Unavailable);
    assert!(report.stopped);
    assert_eq!(report.result, Outcome::Failed);
}

#[test]
fn deadline_and_withdrawal_before_commit_preserve_the_unused_permit() {
    for reason in [Reason::Deadline, Reason::User] {
        let root = tempfile::tempdir().unwrap();
        let (child, mut peer) = crate::sudo::tests::fixture(&root.path().join("group"));
        let mut execution = execution();
        execution.startup = Startup::Prepared(child);
        if reason == Reason::Deadline {
            std::sync::Arc::get_mut(execution.binding.as_mut().unwrap())
                .unwrap()
                .deadline = 0;
        } else {
            let (control, other) = std::os::unix::net::UnixStream::pair().unwrap();
            execution.control = Some(std::sync::Arc::new(control));
            drop(other);
        }
        let mut state = OverlayState::new(Scene::Agent);
        let permit = state.launch_permit();
        assert_eq!(execution.commit(0, |_| Ok(permit.commit())), Err(reason));
        assert!(permit.commit());
        assert_eq!(execution.launch(), Err(Reason::Unavailable));
        let report = execution.stop(reason);
        assert!(report.stopped);
        assert_eq!(report.reason, Some(reason));
        assert_eq!(peer.read(&mut [0]).unwrap(), 0);
        assert!(root.path().join("request.permit").exists());
    }
}

#[test]
fn split_launch_retains_the_child_after_a_lost_acknowledgement() {
    let root = tempfile::tempdir().unwrap();
    let (child, peer) = crate::sudo::tests::fixture(&root.path().join("group"));
    let mut execution = execution();
    execution.startup = Startup::Prepared(child);
    let mut state = OverlayState::new(Scene::Agent);
    assert_eq!(
        execution.commit(0, |_| Ok(state.launch_permit().commit())),
        Ok(true)
    );
    peer.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(execution.launch(), Err(Reason::SessionLost));
    assert!(execution.launched());
    assert_eq!(execution.launch(), Err(Reason::Unavailable));
    std::fs::write(root.path().join("group/cgroup.events"), b"populated 0\n").unwrap();
    let report = execution.stop(Reason::SessionLost);
    assert!(report.stopped);
    assert_eq!(report.result, Outcome::Unknown);
    assert_eq!(report.reason, Some(Reason::SessionLost));
    assert!(!root.path().join("request.permit").exists());
}

#[test]
fn cancellation_after_commit_before_launch_abandons_the_unstarted_child() {
    let root = tempfile::tempdir().unwrap();
    let (child, mut peer) = crate::sudo::tests::fixture(&root.path().join("group"));
    let mut execution = execution();
    execution.may_delegate = true;
    execution.startup = Startup::Prepared(child);
    let mut state = OverlayState::new(Scene::Agent);
    assert_eq!(
        execution.commit(0, |_| Ok(state.launch_permit().commit())),
        Ok(true)
    );
    let report = execution.stop(Reason::User);
    assert_eq!(report.result, Outcome::Cancelled);
    assert!(report.stopped);
    assert!(!execution.launched());
    assert_eq!(execution.launch(), Err(Reason::Unavailable));
    assert_eq!(peer.read(&mut [0]).unwrap(), 0);
    assert!(root.path().join("request.permit").exists());
}
