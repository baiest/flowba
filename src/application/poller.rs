//! Event source for the GUI: reads what other processes (the hook) stored and
//! publishes each new event on the bus exactly once. Swapping polling for a
//! push mechanism later only replaces this type; observers stay the same.

use std::sync::Arc;
use std::sync::atomic::{AtomicI64, Ordering};

use super::observer::EventBus;
use super::ports::{EventStore, StoreResult};
use crate::domain::{Event, EventId};

pub struct StorePoller {
    events: Arc<dyn EventStore>,
    bus: EventBus,
    last_seen: AtomicI64,
}

impl StorePoller {
    pub fn new(events: Arc<dyn EventStore>, bus: EventBus) -> Self {
        Self {
            events,
            bus,
            last_seen: AtomicI64::new(0),
        }
    }

    /// Publishes the newest `limit` stored events (history on startup) and
    /// continues polling after them.
    pub fn prime(&self, limit: usize) -> StoreResult<usize> {
        let events = self.events.recent(limit)?;
        Ok(self.publish(&events))
    }

    /// Publishes up to `batch` events stored since the last call.
    pub fn poll(&self, batch: usize) -> StoreResult<usize> {
        let after = EventId(self.last_seen.load(Ordering::SeqCst));
        let events = self.events.since(after, batch)?;
        Ok(self.publish(&events))
    }

    fn publish(&self, events: &[Event]) -> usize {
        for event in events {
            // GUI observers are in-memory projections; a failure there must
            // not stall the feed, so it is not propagated.
            let _ = self.bus.publish(event);
            self.last_seen.fetch_max(event.id.0, Ordering::SeqCst);
        }
        events.len()
    }
}
