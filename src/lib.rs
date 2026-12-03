//! Flowba core: domain, application (use cases, ports, observer bus) and
//! infrastructure adapters. The GUI and hook binaries are composition roots
//! that wire concrete adapters into the application layer.

pub mod application;
pub mod domain;
pub mod infrastructure;
