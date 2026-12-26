//! One Rune event loop per request. Only the bundled client can receive its PIN.
use keyveil_plugin_pkcs11::{PinRequest, piv};
use rustix::{
    event::{PollFd, PollFlags, Timespec, poll},
    net::sockopt::socket_peercred,
    process::{getppid, getuid},
};
use std::{
    env, fs, io,
    os::{fd::AsFd, unix::net::UnixStream},
    process::ExitCode,
};

fn disconnected(stream: &UnixStream, delay_ms: i64) -> bool {
    let timeout = Timespec {
        tv_sec: 0,
        tv_nsec: delay_ms * 1_000_000,
    };
    !matches!(
        poll(&mut [PollFd::new(stream, PollFlags::IN)], Some(&timeout)),
        Ok(0)
    )
}

fn run() -> Option<()> {
    let stream = UnixStream::from(io::stdin().as_fd().try_clone_to_owned().ok()?);
    let peer = socket_peercred(&stream).ok()?;
    let parent = getppid()?;
    if peer.uid != getuid() || peer.pid != parent {
        return None;
    }
    let client = fs::read_link(format!("/proc/{parent}/exe")).ok()?;
    let exe = env::current_exe().ok()?;
    let source = if client == exe.with_file_name("yubico-piv-tool") {
        "yubico-piv-tool"
    } else if client == exe.with_file_name("pkcs11-tool") {
        "pkcs11-tool"
    } else {
        return None;
    };
    let ended = || getppid() != Some(parent) || disconnected(&stream, 0);
    let args = env::args().skip(1).collect::<Vec<_>>();
    let request = match args.as_slice() {
        [action, delay] if action == "touch" => {
            if !disconnected(
                &stream,
                match delay.as_str() {
                    "always" => 0,
                    "cached" => 300,
                    _ => return None,
                },
            ) {
                piv::touch(source, stream).ok()?;
            }
            return Some(());
        }
        [remaining] if source == "yubico-piv-tool" => {
            let remaining = remaining.parse::<i32>().ok()?;
            let count = u8::try_from(remaining).ok().filter(|&n| n != u8::MAX);
            piv::pin(source, count)
        }
        [module, context, flags, min, max] if source == "pkcs11-tool" => PinRequest::pkcs11(
            module,
            context.parse().ok()?,
            flags.parse().ok()?,
            min.parse().ok()?,
            max.parse().ok()?,
        ),
        _ => return None,
    };
    request.run(&stream, ended).ok()
}

fn main() -> ExitCode {
    if keyveil_credentials::memory::protect().is_err() {
        return ExitCode::FAILURE;
    }
    if run().is_some() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[test]
fn touch_wait_ends_on_disconnect_even_if_the_operation_finishes_during_the_cache_delay() {
    let (client, dialog) = UnixStream::pair().unwrap();
    assert!(!disconnected(&dialog, 0));
    drop(client);
    assert!(disconnected(&dialog, 300));
    assert!(disconnected(&dialog, 0));
}

#[test]
fn touch_completed_before_display_is_skipped_including_the_cached_delay() {
    use std::io::Write;
    for delay in [0, 300] {
        let (mut client, dialog) = UnixStream::pair().unwrap();
        client.write_all(b"S").unwrap();
        assert!(disconnected(&dialog, delay));
    }
}
