//! Dependency-free core: domain policies, ports and the use cases they serve.
//!
//! Dependencies point inward. Adapters implement [`ports`]; [`application`] orchestrates
//! them; [`domain`] holds the rules and never performs I/O or runs a process.
pub mod application;
pub mod domain;
pub mod ports;
