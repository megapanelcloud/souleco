//! Event handlers that rest while nothing needs them.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use soulshale_plugin::{Subscription, raw};

/// Whether a handler has something to do now.
///
/// The server rests kinds of events and not handlers: one at rest is still called as long as
/// another module or plugin uses the same kind. So a handler asks its switch first.
#[derive(Clone, Debug, Default)]
pub struct Switch(Arc<AtomicBool>);

impl Switch {
    /// Whether the handler works. Off until [`set`](Self::set).
    #[must_use]
    pub fn is_on(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    /// Switches the handler of a subscription on or off.
    pub fn set(&self, sub: &Subscription, on: bool) {
        self.0.store(on, Ordering::Relaxed);
        if let Err(e) = raw::events::set_armed(sub.0, on) {
            soulshale_plugin::warn!("could not switch an event handler: {e}");
        }
    }
}
