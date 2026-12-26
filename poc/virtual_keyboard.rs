//! Virtual keyboard for the disposable Wayland test compositors.
use std::{fs, os::fd::AsFd, path::Path, process::Command};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};

struct Seat;
impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Seat {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1 as Manager,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1 as Keyboard,
};
wayland_client::delegate_noop!(Seat: ignore WlSeat);
wayland_client::delegate_noop!(Seat: ignore Manager);
wayland_client::delegate_noop!(Seat: ignore Keyboard);

pub(crate) fn keyboard(socket: &Path, root: &Path) -> (Connection, Keyboard) {
    let conn =
        Connection::from_socket(std::os::unix::net::UnixStream::connect(socket).unwrap()).unwrap();
    let (globals, queue) = registry_queue_init::<Seat>(&conn).unwrap();
    let q = queue.handle();
    let seat: WlSeat = globals.bind(&q, 1..=5, ()).unwrap();
    let manager: Manager = globals.bind(&q, 1..=1, ()).unwrap();
    let device = manager.create_virtual_keyboard(&seat, &q, ());
    let keymap = Command::new("xkbcli")
        .args(["compile-keymap", "--layout", "us,de"])
        .output()
        .unwrap();
    assert!(keymap.status.success());
    let mut bytes = keymap.stdout;
    bytes.push(0);
    let path = root.join("keymap");
    fs::write(&path, &bytes).unwrap();
    let map = fs::File::open(path).unwrap();
    device.keymap(1, map.as_fd(), bytes.len() as u32);
    conn.roundtrip().unwrap();
    (conn, device)
}
