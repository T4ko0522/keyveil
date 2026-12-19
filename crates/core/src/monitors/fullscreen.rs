//! Bounded, read-only foreign-toplevel snapshot. Call outside the UI thread.
use std::{
    collections::{BTreeMap, BTreeSet},
    io,
    os::fd::AsRawFd,
    time::{Duration, Instant},
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    protocol::{wl_callback, wl_output, wl_registry},
};
use wayland_protocols_wlr::foreign_toplevel::v1::client::{
    zwlr_foreign_toplevel_handle_v1 as handle, zwlr_foreign_toplevel_manager_v1 as manager,
};

#[derive(Default)]
struct Window {
    outputs: BTreeSet<u32>,
    fullscreen: bool,
    active: bool,
}
#[derive(Default)]
struct State {
    synced: bool,
    manager: bool,
    outputs: BTreeMap<u32, String>,
    windows: BTreeMap<u32, Window>,
}
impl Dispatch<wl_registry::WlRegistry, ()> for State {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global {
            name,
            interface,
            version,
        } = event
        {
            match interface.as_str() {
                "wl_output" if version >= 4 => {
                    registry.bind::<wl_output::WlOutput, _, _>(name, 4, qh, ());
                }
                "zwlr_foreign_toplevel_manager_v1" if version >= 2 => {
                    registry.bind::<manager::ZwlrForeignToplevelManagerV1, _, _>(
                        name,
                        version.min(3),
                        qh,
                        (),
                    );
                    state.manager = true;
                }
                _ => (),
            }
        }
    }
}
impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event {
            state.outputs.insert(output.id().protocol_id(), name);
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
impl Dispatch<manager::ZwlrForeignToplevelManagerV1, ()> for State {
    fn event(
        _: &mut Self,
        _: &manager::ZwlrForeignToplevelManagerV1,
        _: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
    wayland_client::event_created_child!(State, manager::ZwlrForeignToplevelManagerV1, [0 => (handle::ZwlrForeignToplevelHandleV1, ())]);
}
impl Dispatch<handle::ZwlrForeignToplevelHandleV1, ()> for State {
    fn event(
        state: &mut Self,
        proxy: &handle::ZwlrForeignToplevelHandleV1,
        event: handle::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let id = proxy.id().protocol_id();
        let window = state.windows.entry(id).or_default();
        match event {
            handle::Event::OutputEnter { output } => {
                window.outputs.insert(output.id().protocol_id());
            }
            handle::Event::OutputLeave { output } => {
                window.outputs.remove(&output.id().protocol_id());
            }
            handle::Event::State { state: flags } => {
                let flags = flags
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_ne_bytes(*c))
                    .collect::<Vec<_>>();
                window.fullscreen = flags.contains(&(handle::State::Fullscreen as u32));
                window.active = flags.contains(&(handle::State::Activated as u32));
            }
            handle::Event::Closed => {
                state.windows.remove(&id);
                proxy.destroy();
            }
            _ => (),
        }
    }
}
impl State {
    fn fullscreen(&self) -> BTreeMap<String, Option<bool>> {
        self.outputs
            .iter()
            .map(|(id, name)| {
                let windows = self
                    .windows
                    .values()
                    .filter(|w| w.outputs.contains(id) && w.fullscreen)
                    .collect::<Vec<_>>();
                let fullscreen = if windows.iter().any(|w| w.active) {
                    Some(true)
                } else if windows.is_empty() {
                    Some(false)
                } else {
                    None
                };
                (name.clone(), fullscreen)
            })
            .collect()
    }
}

pub(super) fn read() -> io::Result<BTreeMap<String, Option<bool>>> {
    let connection = Connection::connect_to_env().map_err(io::Error::other)?;
    read_connection(connection)
}
fn read_connection(connection: Connection) -> io::Result<BTreeMap<String, Option<bool>>> {
    let mut queue = connection.new_event_queue::<State>();
    let qh = queue.handle();
    connection.display().get_registry(&qh, ());
    let mut state = State::default();
    let deadline = Instant::now() + Duration::from_millis(300);
    // First barrier receives globals, the second receives bound outputs and toplevels.
    for _ in 0..2 {
        state.synced = false;
        connection.display().sync(&qh, ());
        while !state.synced {
            queue
                .dispatch_pending(&mut state)
                .map_err(io::Error::other)?;
            if state.synced {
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
            let mut fd = libc::pollfd {
                fd: connection.backend().poll_fd().as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let result = unsafe { libc::poll(&mut fd, 1, remaining.as_millis().max(1) as i32) };
            if result == 0 {
                return Err(io::ErrorKind::TimedOut.into());
            }
            if result < 0 {
                return Err(io::Error::last_os_error());
            }
            guard.read().map_err(io::Error::other)?;
        }
    }
    if !state.manager {
        return Err(io::ErrorKind::Unsupported.into());
    }
    Ok(state.fullscreen())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unresponsive_compositor_times_out() {
        let (client, _server) = std::os::unix::net::UnixStream::pair().unwrap();
        let connection = Connection::from_socket(client).unwrap();
        let started = Instant::now();
        assert_eq!(
            read_connection(connection).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }
    #[test]
    fn only_active_fullscreen_toplevels_hide_their_own_output() {
        let mut state = State {
            outputs: [(1, "DP-1".into()), (2, "DP-2".into())].into(),
            ..State::default()
        };
        state.windows.insert(
            1,
            Window {
                outputs: [1].into(),
                fullscreen: true,
                active: false,
            },
        );
        assert_eq!(state.fullscreen()["DP-1"], None);
        state.windows.get_mut(&1).unwrap().active = true;
        assert_eq!(state.fullscreen()["DP-1"], Some(true));
        assert_eq!(state.fullscreen()["DP-2"], Some(false));
    }
}
