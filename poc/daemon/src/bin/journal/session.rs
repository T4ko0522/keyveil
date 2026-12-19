use super::*;
pub(super) fn lifecycle(socket: &Path) -> io::Result<()> {
    let mut watch = keyveil_daemon::StatusClient::connect(socket, true)?;
    let timeout = watch.shutdown_handle()?;
    loop {
        timeout.set_read_timeout(Some(Duration::from_secs(3)))?;
        if watch.read()?.state == keyveil_daemon::State::Idle {
            break;
        }
    }
    drop(timeout);
    drop(watch);
    fn request(client: &mut Client, id: &str, kind: Kind) -> io::Result<()> {
        require(
            client.send(&Request::Request {
                id: id.into(),
                kind,
                deadline_ms: SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap()
                    .as_millis() as u64
                    + 10000,
            })? == Event::Granted { id: id.into() },
        )
    }
    let mut complete = Client::connect(socket)?;
    let id = "KVJ_REQUEST_DUMMY_8472_complete";
    request(&mut complete, id, Kind::Interaction)?;
    require(complete.send(&Request::FinishInteraction { id: id.into() })? == Event::Idle)?;
    drop(complete);
    let mut cancel = Client::connect(socket)?;
    let id = "KVJ_REQUEST_DUMMY_8472_cancel";
    request(&mut cancel, id, Kind::Notification)?;
    require(cancel.send(&Request::Cancel { id: id.into() })? == Event::Revoked { id: id.into() })?;
    require(cancel.send(&Request::Release { id: id.into() })? == Event::Idle)?;
    drop(cancel);
    let mut disconnected = Client::connect(socket)?;
    let id = "KVJ_REQUEST_DUMMY_8472_disconnect";
    request(&mut disconnected, id, Kind::Notification)?;
    let mut next = Client::connect(socket)?;
    let next_id = "KVJ_REQUEST_DUMMY_8472_next";
    require(
        next.send(&Request::Request {
            id: next_id.into(),
            kind: Kind::Interaction,
            deadline_ms: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_millis() as u64
                + 10000,
        })? == Event::Queued,
    )?;
    drop(disconnected);
    let started = Instant::now();
    loop {
        match next.send(&Request::Poll)? {
            Event::Granted { id } if id == next_id => break,
            Event::Queued => {
                require(started.elapsed() < Duration::from_secs(2))?;
                thread::sleep(Duration::from_millis(10));
            }
            _ => return Err(io::Error::other("unexpected lifecycle result")),
        }
    }
    require(next.send(&Request::FinishInteraction { id: next_id.into() })? == Event::Idle)?;
    Ok(())
}
