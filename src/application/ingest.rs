//! Use case: ingest one raw hook payload.

use std::fmt;
use std::sync::Arc;

use super::normalize::{NormalizeError, normalize};
use super::observer::{EventBus, ObserverFailure};
use super::ports::{AppendOutcome, Clock, EventStore, StoreError};
use crate::domain::Event;

#[derive(Debug)]
pub enum IngestOutcome {
    Inserted {
        event: Box<Event>,
        observer_failures: Vec<ObserverFailure>,
    },
    Duplicate,
}

#[derive(Debug)]
pub enum IngestError {
    Normalize(NormalizeError),
    Store(StoreError),
}

impl fmt::Display for IngestError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Normalize(e) => write!(f, "invalid hook payload: {e}"),
            Self::Store(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for IngestError {}

pub struct IngestHookEvent {
    events: Arc<dyn EventStore>,
    clock: Arc<dyn Clock>,
    bus: EventBus,
}

impl IngestHookEvent {
    pub fn new(events: Arc<dyn EventStore>, clock: Arc<dyn Clock>, bus: EventBus) -> Self {
        Self { events, clock, bus }
    }

    /// Normalize, store, and publish only if the event is new.
    pub fn execute(&self, raw: &str) -> Result<IngestOutcome, IngestError> {
        let event = normalize(raw, self.clock.now_millis()).map_err(IngestError::Normalize)?;
        match self.events.append(&event).map_err(IngestError::Store)? {
            AppendOutcome::Duplicate => Ok(IngestOutcome::Duplicate),
            AppendOutcome::Inserted(event) => {
                let observer_failures = self.bus.publish(&event);
                Ok(IngestOutcome::Inserted {
                    event,
                    observer_failures,
                })
            }
        }
    }
}
