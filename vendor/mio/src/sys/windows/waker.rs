use crate::sys::windows::Event;
use crate::sys::windows::Selector;
use crate::Token;

use super::iocp::CompletionPort;
use super::selector::{is_shortage, Wakeup, SHORTAGE_RETRY};
use std::io;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

#[derive(Debug)]
pub struct Waker {
    token: Token,
    port: Arc<CompletionPort>,
    /// stencil patch: what it shares with the selector's polls.
    wakeup: Arc<Wakeup>,
}

impl Waker {
    pub fn new(selector: &Selector, token: Token) -> io::Result<Waker> {
        Ok(Waker {
            token,
            port: selector.clone_port(),
            wakeup: selector.inner.wakeup(token),
        })
    }

    pub fn wake(&self) -> io::Result<()> {
        // stencil patch: the wake is left pending for the next poll, and a
        // completion packet is posted only when a thread may be waiting on
        // the port. One short of nonpaged pool is posted again until it
        // goes through or that wait ends (the next poll delivers it then);
        // upstream posted on every wake and returned the error, on which
        // Tokio panicked ("failed to wake I/O driver").
        self.wakeup.pending.store(true, Ordering::SeqCst);
        if !self.wakeup.is_polling.load(Ordering::SeqCst) {
            return Ok(());
        }

        let mut ev = Event::new(self.token);
        ev.set_readable();

        let mut pause = Duration::from_millis(1);
        loop {
            match self.port.post(ev.to_completion_status()) {
                Err(e) if is_shortage(&e) => {
                    if !self.wakeup.is_polling.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    thread::sleep(pause);
                    pause = (pause * 2).min(SHORTAGE_RETRY);
                }
                result => return result,
            }
        }
    }
}
