//! Observer pattern: every stored event is published to subscribed observers
//! (session tracking, attention detection, UI feeds) without the publisher
//! knowing who they are.

use std::sync::Arc;

use super::ports::StoreError;
use crate::domain::Event;

pub trait EventObserver: Send + Sync {
    fn name(&self) -> &'static str;
    fn on_event(&self, event: &Event) -> Result<(), StoreError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObserverFailure {
    pub observer: &'static str,
    pub error: StoreError,
}

#[derive(Default, Clone)]
pub struct EventBus {
    observers: Vec<Arc<dyn EventObserver>>,
}

impl EventBus {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn subscribe(&mut self, observer: Arc<dyn EventObserver>) {
        self.observers.push(observer);
    }

    /// Notifies every observer in subscription order. A failing observer does
    /// not stop the others; failures are returned for the caller to report.
    pub fn publish(&self, event: &Event) -> Vec<ObserverFailure> {
        self.observers
            .iter()
            .filter_map(|o| {
                o.on_event(event).err().map(|error| ObserverFailure {
                    observer: o.name(),
                    error,
                })
            })
            .collect()
    }
}
