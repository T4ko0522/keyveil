//! P07: issue only CTAPHID_INIT and authenticatorSelection on an explicit FIDO device.
use keyveil_daemon::selection::{SelectionEvent, SelectionNotification};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::fd::AsRawFd,
    path::Path,
    time::{Duration, Instant},
};

fn send(device: &mut File, channel: [u8; 4], command: u8, payload: &[u8]) -> io::Result<()> {
    let mut packet = [0; 65]; // hidraw report ID 0
    packet[1..5].copy_from_slice(&channel);
    packet[5] = command;
    packet[7] = payload.len() as u8;
    packet[8..8 + payload.len()].copy_from_slice(payload);
    if device.write(&packet)? != packet.len() {
        return Err(io::ErrorKind::WriteZero.into());
    }
    Ok(())
}
fn read(device: &mut File, deadline: Instant) -> io::Result<[u8; 64]> {
    let mut fd = libc::pollfd {
        fd: device.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let ms = deadline
        .saturating_duration_since(Instant::now())
        .as_millis() as i32;
    if ms == 0 || unsafe { libc::poll(&mut fd, 1, ms) } == 0 {
        return Err(io::ErrorKind::TimedOut.into());
    }
    if fd.revents != libc::POLLIN {
        return Err(io::ErrorKind::BrokenPipe.into());
    }
    let mut report = [0; 64];
    if device.read(&mut report)? != report.len() {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(report)
}
fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [keyveil, path] = args.as_slice() else {
        return Err(io::Error::other(
            "usage: selection /path/to/keyveil /dev/hidrawN",
        ));
    };
    let mut device = File::options().read(true).write(true).open(path)?;
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let meta = device.metadata()?;
    if !meta.file_type().is_char_device() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let descriptor = format!(
        "/sys/dev/char/{}:{}/device/report_descriptor",
        libc::major(meta.rdev()),
        libc::minor(meta.rdev())
    );
    if !fs::read(descriptor)?.starts_with(&[0x06, 0xd0, 0xf1, 0x09, 0x01, 0xa1, 0x01]) {
        return Err(io::Error::other("FIDO HID device required"));
    }
    let mut nonce = [0; 8];
    File::open("/dev/urandom")?.read_exact(&mut nonce)?;
    send(&mut device, [0xff; 4], 0x86, &nonce)?;
    let deadline = Instant::now() + Duration::from_secs(3);
    let channel = loop {
        let frame = read(&mut device, deadline)?;
        if frame[..7] == [255, 255, 255, 255, 0x86, 0, 17]
            && frame[7..15] == nonce
            && frame[23] & 4 != 0
        {
            break frame[15..19].try_into().unwrap();
        }
    };
    let mut notification = SelectionNotification::new(channel)?;
    send(&mut device, channel, 0x90, &[0x0b])?;
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        let frame = read(&mut device, deadline)?;
        match notification.observe(Path::new(keyveil), &frame)? {
            Some(SelectionEvent::Confirmed) => return Ok(()),
            Some(SelectionEvent::Ended) => return Err(io::Error::other("selection not confirmed")),
            _ => (),
        }
    }
}
