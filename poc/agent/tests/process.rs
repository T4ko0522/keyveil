use keyveil_agent::{DirectChild, Invocation, LaunchGate};
use std::{path::PathBuf, time::Instant};
fn invocation(args: &[&str]) -> Invocation {
    let mut input = vec![
        "--impact".into(),
        "fixture".into(),
        "--".into(),
        env!("CARGO_BIN_EXE_keyveil-agent-poc").into(),
    ];
    input.extend(args.iter().map(|s| s.to_string()));
    Invocation::parse(&input, PathBuf::from("/tmp")).unwrap()
}
#[test]
fn output_arguments_cwd_and_exit_code_return_unchanged() {
    let mut gate = LaunchGate::new(false);
    gate.presented(Some(1), 0).unwrap();
    let out = DirectChild::spawn(
        &invocation(&["echo", "", "a\nb", "'", "$HOME"]),
        &mut gate,
        0,
    )
    .unwrap()
    .wait()
    .unwrap();
    assert_eq!(out.status.code(), Some(7));
    assert_eq!(
        String::from_utf8(out.stdout).unwrap(),
        "/tmp\n\"\"\n\"a\\nb\"\n\"'\"\n\"$HOME\"\n"
    );
    assert_eq!(out.stderr, b"fixture stderr\n");
}
#[test]
fn cancellation_reaps_the_test_child() {
    let mut gate = LaunchGate::new(false);
    gate.presented(Some(1), 0).unwrap();
    let mut child = DirectChild::spawn(&invocation(&["wait"]), &mut gate, 0).unwrap();
    let started = Instant::now();
    let status = child.cancel().unwrap();
    assert!(!status.success());
    assert!(started.elapsed().as_secs() < 5);
}
#[test]
fn cancellation_before_launch_starts_nothing() {
    let mut gate = LaunchGate::new(true);
    gate.presented(Some(1), 0).unwrap();
    gate.cancel();
    assert!(DirectChild::spawn(&invocation(&["wait"]), &mut gate, 3000).is_err());
}
#[test]
fn cancellation_stops_descendant_side_effects() {
    use std::io::{BufRead, BufReader};
    let path = std::env::temp_dir().join(format!("keyveil-descendant-{}", std::process::id()));
    let mut gate = LaunchGate::new(false);
    gate.presented(Some(1), 0).unwrap();
    let mut child =
        DirectChild::spawn(&invocation(&["tree", path.to_str().unwrap()]), &mut gate, 0).unwrap();
    let mut reader = BufReader::new(child.take_stdout().unwrap());
    let mut ready = String::new();
    reader.read_line(&mut ready).unwrap();
    assert_eq!(ready, "tree started\n");
    let result = child.cancel_group().unwrap();
    assert!(!result.child_status.success());
    std::thread::sleep(std::time::Duration::from_millis(350));
    assert!(!path.exists());
}
#[test]
fn repeated_cancellation_is_rejected_after_reaping() {
    let mut gate = LaunchGate::new(false);
    gate.presented(Some(1), 0).unwrap();
    let mut child = DirectChild::spawn(&invocation(&["wait"]), &mut gate, 0).unwrap();
    child.cancel_group().unwrap();
    assert!(child.cancel_group().is_err());
}
#[test]
fn exit_code_classifies_unobserved_execution_without_implying_authentication() {
    use keyveil_agent::{AuthenticationState, ExecutionState, Outcome};
    for (args, code, expected) in [
        (
            &[
                "mock-cache",
                "true",
                "-A",
                "--",
                "/mock/unused-target",
                "literal argument",
            ][..],
            0,
            Outcome::Success,
        ),
        (&["echo"][..], 7, Outcome::Failed),
    ] {
        let mut gate = LaunchGate::new(false);
        gate.presented(Some(1), 0).unwrap();
        let child = DirectChild::spawn(&invocation(args), &mut gate, 0).unwrap();
        let output = child.wait_observed(&mut gate).unwrap();
        assert_eq!(output.status.code(), Some(code));
        assert_eq!(gate.exit_code(), Some(code));
        assert_eq!(gate.execution(), ExecutionState::Finished(expected));
        assert_eq!(gate.authentication(), AuthenticationState::Unknown);
    }
}
#[test]
fn confirmed_execution_exit_does_not_imply_authentication_result() {
    use keyveil_agent::{AuthenticationState, ExecutionState, Outcome};
    for (args, expected) in [
        (
            &[
                "mock-cache",
                "true",
                "-A",
                "--",
                "/mock/unused-target",
                "literal argument",
            ][..],
            Outcome::Success,
        ),
        (&["echo"][..], Outcome::Failed),
    ] {
        let mut gate = LaunchGate::new(false);
        gate.presented(Some(1), 0).unwrap();
        let mut child = DirectChild::spawn(&invocation(args), &mut gate, 0).unwrap();
        use std::io::{BufRead, BufReader};
        let mut reader = BufReader::new(child.take_stdout().unwrap());
        let mut acknowledgement = String::new();
        reader.read_line(&mut acknowledgement).unwrap();
        assert!(!acknowledgement.is_empty());
        gate.observe_execution_started().unwrap();
        child.wait_observed(&mut gate).unwrap();
        assert_eq!(gate.execution(), ExecutionState::Finished(expected));
        assert_eq!(gate.authentication(), AuthenticationState::Unknown);
    }
}
#[test]
fn authentication_and_unconfirmed_stop_are_independent_observations() {
    use keyveil_agent::{AuthenticationState, ExecutionState, Outcome};
    let mut gate = LaunchGate::new(false);
    gate.presented(Some(1), 0).unwrap();
    let mut child = DirectChild::spawn(&invocation(&["wait"]), &mut gate, 0).unwrap();
    gate.observe_authentication(false).unwrap();
    assert_eq!(gate.authentication(), AuthenticationState::Rejected);
    gate.cancel();
    let reaped = child.cancel_group().unwrap();
    assert!(!reaped.child_status.success());
    // A reaped child is insufficient when the caller has no tree-stop confirmation.
    gate.observe_stopped(false).unwrap();
    assert_eq!(gate.execution(), ExecutionState::Finished(Outcome::Unknown));
    assert_eq!(gate.authentication(), AuthenticationState::Rejected);
}
#[test]
fn explicit_authentication_and_successful_exit_remain_independent_after_completion() {
    use keyveil_agent::{AuthenticationState, ExecutionState, Outcome};
    let mut gate = LaunchGate::new(false);
    gate.presented(Some(1), 0).unwrap();
    let child = DirectChild::spawn(
        &invocation(&[
            "mock-cache",
            "true",
            "-A",
            "--",
            "/mock/unused-target",
            "literal argument",
        ]),
        &mut gate,
        0,
    )
    .unwrap();
    gate.observe_authentication(true).unwrap();
    child.wait_observed(&mut gate).unwrap();
    assert_eq!(gate.exit_code(), Some(0));
    assert_eq!(gate.authentication(), AuthenticationState::Accepted);
    assert_eq!(gate.execution(), ExecutionState::Finished(Outcome::Success));
    assert!(gate.observe_execution_started().is_err());
    gate.cancel();
    assert_eq!(gate.exit_code(), Some(0));
    assert_eq!(gate.authentication(), AuthenticationState::Accepted);
    assert_eq!(gate.execution(), ExecutionState::Finished(Outcome::Success));
}
#[test]
fn confirmed_stop_is_required_to_report_cancelled_after_launch() {
    use keyveil_agent::{ExecutionState, Outcome};
    let mut gate = LaunchGate::new(false);
    gate.presented(Some(1), 0).unwrap();
    let mut child = DirectChild::spawn(&invocation(&["wait"]), &mut gate, 0).unwrap();
    gate.observe_execution_started().unwrap();
    gate.cancel();
    let result = child.cancel_group().unwrap();
    // This fixture has no descendants and its sole process has been reaped.
    assert!(result.group_gone);
    gate.observe_stopped(true).unwrap();
    assert_eq!(
        gate.execution(),
        ExecutionState::Finished(Outcome::Cancelled)
    );
    assert!(gate.observe_stopped(true).is_err());
}
#[test]
fn launch_failure_is_unknown_and_cannot_be_retried() {
    use keyveil_agent::{ExecutionState, Outcome};
    let mut gate = LaunchGate::new(false);
    gate.presented(Some(1), 0).unwrap();
    let mut request = invocation(&["wait"]);
    request.executable = "/nonexistent/keyveil-test-fixture".into();
    assert!(DirectChild::spawn(&request, &mut gate, 0).is_err());
    assert_eq!(gate.execution(), ExecutionState::Finished(Outcome::Unknown));
    assert!(!gate.ready(100));
}
