//! Read-only registry capabilities. No output or toplevel objects are bound.
use rustix::event::{PollFd, PollFlags, Timespec, poll};
use std::{
    io,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle,
    protocol::{wl_callback, wl_registry},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub layer_shell: bool,
    pub presentation: bool,
}

pub fn capabilities() -> io::Result<Capabilities> {
    read(Connection::connect_to_env().map_err(io::Error::other)?)
}

#[derive(Default)]
struct State {
    synced: bool,
    capabilities: Capabilities,
}
impl State {
    fn advertise(&mut self, interface: &str, version: u32) {
        if version == 0 {
            return;
        }
        match interface {
            "zwlr_layer_shell_v1" => self.capabilities.layer_shell = true,
            "wp_presentation" => self.capabilities.presentation = true,
            _ => (),
        }
    }
}
impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            interface, version, ..
        } = event
        {
            state.advertise(&interface, version);
        }
    }
}
impl Dispatch<wl_callback::WlCallback, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_callback::WlCallback,
        _: wl_callback::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        state.synced = true;
    }
}
fn read(connection: Connection) -> io::Result<Capabilities> {
    let mut queue = connection.new_event_queue::<State>();
    let qh = queue.handle();
    connection.display().get_registry(&qh, ());
    connection.display().sync(&qh, ());
    let mut state = State::default();
    wait_for(
        &connection,
        &mut queue,
        &mut state,
        |s| s.synced,
        Instant::now() + Duration::from_millis(300),
    )?;
    Ok(state.capabilities)
}

/// Dispatch one sync barrier within the caller's overall deadline.
pub(super) fn wait_for<D: 'static>(
    connection: &Connection,
    queue: &mut EventQueue<D>,
    state: &mut D,
    done: impl Fn(&D) -> bool,
    deadline: Instant,
) -> io::Result<()> {
    while !done(state) {
        queue.dispatch_pending(state).map_err(io::Error::other)?;
        if done(state) {
            break;
        }
        connection.flush().map_err(io::Error::other)?;
        let Some(guard) = queue.prepare_read() else {
            continue;
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let timeout = Timespec::try_from(remaining).map_err(io::Error::other)?;
        let backend = connection.backend();
        let fd = PollFd::from_borrowed_fd(backend.poll_fd(), PollFlags::IN);
        if poll(&mut [fd], Some(&timeout))? == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        guard.read().map_err(io::Error::other)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unresponsive_compositor_times_out() {
        let (client, _server) = std::os::unix::net::UnixStream::pair().unwrap();
        let started = Instant::now();
        assert_eq!(
            read(Connection::from_socket(client).unwrap())
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn protocol_advertisements_require_supported_versions() {
        let mut state = State::default();
        state.advertise("zwlr_layer_shell_v1", 0);
        state.advertise("wp_presentation", 0);
        assert_eq!(state.capabilities, Capabilities::default());
        state.advertise("zwlr_layer_shell_v1", 4);
        state.advertise("wp_presentation", 1);
        assert_eq!(
            state.capabilities,
            Capabilities {
                layer_shell: true,
                presentation: true
            }
        );
    }
    #[test]
    #[ignore = "reads the current Wayland registry"]
    fn current_registry() {
        let found = capabilities().unwrap();
        println!(
            "layer_shell={} presentation={}",
            found.layer_shell, found.presentation
        );
        assert!(found.layer_shell && found.presentation);
    }
}
