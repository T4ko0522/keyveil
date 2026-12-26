//! Keep a pointer attached while driving the private headless compositor.
use std::path::Path;
struct Seat;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalListContents, registry_queue_init},
    protocol::wl_registry,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};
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
wayland_client::delegate_noop!(Seat: ignore ZwlrVirtualPointerManagerV1);
wayland_client::delegate_noop!(Seat: ignore ZwlrVirtualPointerV1);
pub fn pointer(socket: &Path) -> (Connection, ZwlrVirtualPointerV1) {
    let conn =
        Connection::from_socket(std::os::unix::net::UnixStream::connect(socket).unwrap()).unwrap();
    let (globals, queue) = registry_queue_init::<Seat>(&conn).unwrap();
    let q = queue.handle();
    let manager: ZwlrVirtualPointerManagerV1 = globals.bind(&q, 1..=2, ()).unwrap();
    let device = manager.create_virtual_pointer(None, &q, ());
    conn.roundtrip().unwrap();
    (conn, device)
}
