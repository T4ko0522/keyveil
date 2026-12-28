//! Rune runs on the caller's thread. The owner keeps servicing its lease before
//! the first frame and until the UI loop has actually returned.
use keyveil_overlay::{OverlayState, ui};
use std::{
    io,
    sync::mpsc::{self, Receiver, Sender},
    thread,
};

pub enum PanelEvent<P> {
    Ready {
        panel: P,
        close: Box<dyn FnOnce() + Send>,
    },
    Exited,
}

pub fn with_panel<R: Send>(
    state: OverlayState,
    output: keyveil_core::Overlay,
    worker: impl FnOnce(Sender<()>, Receiver<PanelEvent<ui::Panel>>) -> R + Send,
) -> io::Result<R> {
    drive(worker, |events| {
        let _ = ui::launch(state, output, move |panel, app| {
            let handle = panel.clone();
            let on_close = CloseOnDrop(Some(move || {
                handle.close();
                app.quit();
            }));
            let _ = events.send(PanelEvent::Ready {
                panel,
                close: Box::new(move || drop(on_close)),
            });
        });
    })
}

// Dropping an unhandled Ready (including during unwinding) must also quit Rune.
struct CloseOnDrop<F: FnOnce()>(Option<F>);
impl<F: FnOnce()> Drop for CloseOnDrop<F> {
    fn drop(&mut self) {
        if let Some(close) = self.0.take() {
            close();
        }
    }
}

pub(crate) fn drive<R: Send, P: Send>(
    worker: impl FnOnce(Sender<()>, Receiver<PanelEvent<P>>) -> R + Send,
    launch: impl FnOnce(Sender<PanelEvent<P>>),
) -> io::Result<R> {
    let (open, requested) = mpsc::channel();
    let (events, ui) = mpsc::channel();
    // Drop the UI sender before scope joins the owner, even on a launcher panic.
    thread::scope(move |scope| {
        let owner = thread::Builder::new()
            .name("sudo-request".into())
            .spawn_scoped(scope, move || worker(open, ui))?;
        if requested.recv().is_ok() {
            launch(events.clone());
            let _ = events.send(PanelEvent::Exited);
        }
        owner
            .join()
            .map_err(|_| io::Error::other("request worker stopped"))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panicking_launcher_cannot_leave_the_owner_waiting_for_exit() {
        let (released, observed) = mpsc::channel();
        let result = std::panic::catch_unwind(|| {
            drive::<_, ()>(
                move |open, events| {
                    open.send(()).unwrap();
                    let event = events.recv_timeout(std::time::Duration::from_millis(500));
                    released
                        .send(matches!(event, Err(mpsc::RecvTimeoutError::Disconnected)))
                        .unwrap();
                },
                |_| panic!("launch failed"),
            )
        });
        assert!(result.is_err());
        assert!(observed.recv().unwrap());
    }

    #[test]
    fn rejection_skips_the_ui_and_startup_failure_still_reports_exit() {
        drive::<_, ()>(|_, _| (), |_| panic!("unexpected UI")).unwrap();
        drive::<_, ()>(
            |open, events| {
                open.send(()).unwrap();
                assert!(matches!(events.recv(), Ok(PanelEvent::Exited)));
            },
            |_| {},
        )
        .unwrap();
    }

    #[test]
    fn close_requests_quit_but_only_loop_return_acknowledges_exit() {
        let (quit, quitting) = mpsc::channel();
        let (resume, resume_ui) = mpsc::channel();
        drive(
            |open, events| {
                open.send(()).unwrap();
                let PanelEvent::Ready { close, .. } = events.recv().unwrap() else {
                    panic!()
                };
                close();
                assert!(matches!(events.try_recv(), Err(mpsc::TryRecvError::Empty)));
                resume.send(()).unwrap();
                assert!(matches!(events.recv(), Ok(PanelEvent::Exited)));
            },
            |events| {
                let _ = events.send(PanelEvent::Ready {
                    panel: (),
                    close: Box::new(move || quit.send(()).unwrap()),
                });
                quitting.recv().unwrap();
                resume_ui.recv().unwrap();
            },
        )
        .unwrap();
    }
}
