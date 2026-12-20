//! Observe one authenticatorSelection issued by the calling FIDO client.
#[derive(Debug, PartialEq, Eq)]
pub enum SelectionEvent {
    Waiting,
    Confirmed,
    Ended,
}

struct Selection {
    channel: [u8; 4],
    waiting: bool,
    ended: bool,
}

impl Selection {
    fn new(channel: [u8; 4]) -> Self {
        Self {
            channel,
            waiting: false,
            ended: false,
        }
    }

    fn receive(&mut self, report: &[u8]) -> Option<SelectionEvent> {
        if self.ended || !report.starts_with(&self.channel) {
            return None;
        }
        // CTAPHID_KEEPALIVE, payload length one, UPNEEDED or PROCESSING.
        match report.get(4..8) {
            Some([0xbb, 0, 1, 2]) => {
                (!std::mem::replace(&mut self.waiting, true)).then_some(SelectionEvent::Waiting)
            }
            Some([0xbb, 0, 1, 1]) => None,
            response => {
                self.ended = true;
                Some(if self.waiting && response == Some(&[0x90, 0, 1, 0][..]) {
                    SelectionEvent::Confirmed
                } else {
                    SelectionEvent::Ended
                })
            }
        }
    }
}

/// The client owns the selection operation and supplies its response frames.
/// Only a request ID and the confirmation reach the notification process.
pub struct SelectionNotification {
    selection: Selection,
    id: String,
    child: Option<std::process::Child>,
}

impl SelectionNotification {
    pub fn new(channel: [u8; 4]) -> std::io::Result<Self> {
        let id = std::fs::read_to_string("/proc/sys/kernel/random/uuid")?
            .trim()
            .to_owned();
        Ok(Self {
            selection: Selection::new(channel),
            id,
            child: None,
        })
    }

    pub fn observe(
        &mut self,
        keyveil: &std::path::Path,
        report: &[u8],
    ) -> std::io::Result<Option<SelectionEvent>> {
        use std::process::{Command, Stdio};
        let event = self.selection.receive(report);
        match event {
            Some(SelectionEvent::Waiting) => {
                self.child = Some(
                    Command::new(keyveil)
                        .args(["notify", "--request-id", &self.id])
                        .stdin(Stdio::piped())
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()?,
                );
            }
            Some(SelectionEvent::Confirmed | SelectionEvent::Ended) => {
                self.finish(event == Some(SelectionEvent::Confirmed));
            }
            None => (),
        }
        Ok(event)
    }
}

impl SelectionNotification {
    fn finish(&mut self, confirmed: bool) {
        use std::io::Write;
        if let Some(mut child) = self.child.take() {
            if let Some(mut pipe) = child.stdin.take()
                && confirmed
            {
                let _ = writeln!(pipe, "confirmed {}", self.id);
            }
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
    }
}
impl Drop for SelectionNotification {
    fn drop(&mut self) {
        self.finish(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn selection_needs_user_presence_then_success_on_its_channel() {
        let wait = [1, 2, 3, 4, 0xbb, 0, 1, 2];
        let ok = [1, 2, 3, 4, 0x90, 0, 1, 0];
        let mut s = Selection::new([1, 2, 3, 4]);
        assert_eq!(s.receive(&wait), Some(SelectionEvent::Waiting));
        assert_eq!(s.receive(&wait), None);
        assert_eq!(s.receive(&[4, 3, 2, 1, 0x90, 0, 1, 0]), None);
        assert_eq!(s.receive(&ok), Some(SelectionEvent::Confirmed));
        assert_eq!(s.receive(&ok), None);
        let mut s = Selection::new([1, 2, 3, 4]);
        assert_eq!(s.receive(&ok), Some(SelectionEvent::Ended));
        for error in [
            [1, 2, 3, 4, 0x90, 0, 1, 0x2d],
            [1, 2, 3, 4, 0xbf, 0, 1, 0],
            [1, 2, 3, 4, 0x90, 0, 2, 0],
        ] {
            let mut s = Selection::new([1, 2, 3, 4]);
            s.receive(&wait);
            assert_eq!(s.receive(&error), Some(SelectionEvent::Ended));
            assert_eq!(s.receive(&ok), None);
        }
    }
}
