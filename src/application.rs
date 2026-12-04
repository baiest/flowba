//! Use cases and the ports they depend on. Knows nothing about SQLite or Slint.

pub mod changes;
pub mod forget;
pub mod ingest;
pub mod live;
pub mod normalize;
pub mod observer;
pub mod observers;
pub mod overview;
pub mod plan;
pub mod poller;
pub mod ports;
pub mod pull_requests;
pub mod timeline;
pub mod titles;
pub mod update;
pub mod view;
