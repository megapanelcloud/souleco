//! Shuts out changes of saved data once the plugin stops. The server does not wait for calls that
//! still run, and what an old plugin writes late would replace what the new one has read.

use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Duration;

use crate::core::util::lock;

/// How long stopping waits for changes that run.
const WAIT: Duration = Duration::from_secs(2);

#[derive(Default)]
struct State {
    closed: bool,
    running: u32,
}

#[derive(Default)]
pub struct Gate {
    state: Mutex<State>,
    left: Condvar,
}

/// A change that runs; stopping waits until it is dropped.
pub struct Pass<'g>(&'g Gate);

impl Gate {
    /// `None` once the gate is closed.
    pub fn enter(&self) -> Option<Pass<'_>> {
        let mut state = lock(&self.state);
        if state.closed {
            return None;
        }
        state.running += 1;
        Some(Pass(self))
    }

    /// Lets nothing in any more and waits for what is inside.
    pub fn close(&self) {
        let mut state = lock(&self.state);
        state.closed = true;
        let _ = self
            .left
            .wait_timeout_while(state, WAIT, |state| state.running > 0)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

impl Drop for Pass<'_> {
    fn drop(&mut self) {
        lock(&self.0.state).running -= 1;
        self.0.left.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use super::*;

    #[test]
    fn closing_waits_for_what_runs_and_lets_nothing_in() {
        let (gate, done) = (Arc::new(Gate::default()), Arc::new(AtomicBool::new(false)));
        let (inside, ready) = std::sync::mpsc::channel();
        let (g, d) = (Arc::clone(&gate), Arc::clone(&done));
        let worker = std::thread::spawn(move || {
            let pass = g.enter();
            inside.send(pass.is_some()).unwrap();
            std::thread::sleep(Duration::from_millis(100));
            d.store(true, Ordering::Release);
        });
        assert!(ready.recv().unwrap());
        gate.close();
        assert!(done.load(Ordering::Acquire));
        assert!(gate.enter().is_none());
        worker.join().unwrap();
    }
}
