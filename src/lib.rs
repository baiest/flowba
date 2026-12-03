//! Flowba core: domain, application (use cases, ports, observer bus) and
//! infrastructure adapters. The GUI and hook binaries are composition roots
//! that wire concrete adapters into the application layer.

/// This build's version, e.g. `0.0.1-beta.1`.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub mod application;
pub mod domain;
pub mod infrastructure;
