use super::*;

fn call() -> Value {
    json!({"name":"sudo","arguments":{"impact":"test","executable":"/bin/echo","arguments":["","a b","x\ny","\""],"cwd":"/tmp"}})
}

#[test]
fn exact_arguments_are_required() {
    let request = Request::parse(&call()).unwrap();
    assert_eq!(request.inv.arguments, ["", "a b", "x\ny", "\""]);
    for (key, value) in [
        ("impact", json!(" ")),
        ("executable", json!("relative")),
        ("cwd", json!(".")),
        ("arguments", json!([0])),
        ("arguments", json!(["\0"])),
        ("approve", json!(true)),
        ("use_auth_cache", json!(true)),
        ("auth_mode", json!("password")),
        ("password", json!("dummy")),
    ] {
        let mut bad = call();
        bad["arguments"][key] = value;
        assert!(Request::parse(&bad).is_none());
    }
    assert!(keyveil_agent::json::parse(br#"{"arguments":[],"arguments":[]}"#).is_none());
}

#[test]
fn reused_ids_and_premature_calls_never_start() {
    let mut session = Session::default();
    let request = |id: u8| json!({"jsonrpc":"2.0","id":id,"method":"tools/call","params":call()});
    assert!(matches!(session.dispatch(request(0)), Action::Reply(_)));
    let _ = session.dispatch(json!({"jsonrpc":"2.0","method":"initialize","id":1,"params":{"protocolVersion":VERSION,"capabilities":{},"clientInfo":{"name":"test","version":"1"}}}));
    let _ = session.dispatch(json!({"jsonrpc":"2.0","method":"notifications/initialized"}));
    assert!(matches!(session.dispatch(request(2)), Action::Start(_, _)));
    assert!(matches!(session.dispatch(request(2)), Action::Reply(_)));
    assert!(matches!(
        session.dispatch(
            json!({"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":2}})
        ),
        Action::Cancel(_)
    ));
}

#[test]
fn losing_the_private_control_pipe_cancels_the_worker() {
    let (parent, child) = UnixStream::pair().unwrap();
    assert!(!withdrawn(&child));
    parent.shutdown(std::net::Shutdown::Write).unwrap();
    assert!(withdrawn(&child));
}

#[test]
fn private_control_data_cancels_without_consuming_it() {
    use std::io::Read;
    let (mut parent, mut child) = UnixStream::pair().unwrap();
    parent.write_all(b"cancel").unwrap();
    assert!(withdrawn(&child));
    let mut bytes = [0; 6];
    child.read_exact(&mut bytes).unwrap();
    assert_eq!(&bytes, b"cancel");
}

#[test]
fn non_string_method_never_starts_a_request() {
    let mut session = Session::default();
    for method in [Value::Null, json!(1), json!(["tools/call"]), json!({})] {
        assert!(matches!(
            session.dispatch(json!({"jsonrpc":"2.0","id":1,"method":method,"params":call()})),
            Action::Reply(_)
        ));
    }
}

#[test]
fn stalled_output_never_delays_withdrawal() {
    struct Stalled(mpsc::Receiver<()>);
    impl Write for Stalled {
        fn write(&mut self, _: &[u8]) -> io::Result<usize> {
            let _ = self.0.recv();
            Err(io::ErrorKind::BrokenPipe.into())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let (release, wait) = mpsc::channel();
    let output = Outbox::new(Stalled(wait));
    let (control, worker) = UnixStream::pair().unwrap();
    output.send(json!({"id":1})).unwrap();
    control.shutdown(std::net::Shutdown::Write).unwrap();
    assert!(withdrawn(&worker));
    assert!((0..16).any(|_| output.send(Value::Null).is_err()));
    drop(release);
}
