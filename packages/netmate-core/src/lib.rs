//! Platform-independent core for NetMate.
//!
//! The crate owns everything that must behave identically on every desktop:
//! the versioned IPC protocol, the persisted configuration model, system
//! credential references, portal authentication, the recovery state machine,
//! the SQLite log journal and signed update verification.
//!
//! UI crates only exchange JSON DTOs with `netmate-agent`; they never link the
//! authentication or storage code directly. That boundary keeps credentials
//! out of the UI process and makes the protocol the single compatibility point.
//!
//! Module map:
//! - [`protocol`] defines commands and request/response envelopes.
//! - [`model`] contains serializable configuration and runtime snapshots.
//! - [`store`] persists configuration and resolves OS keyring references.
//! - [`auth`] talks to the campus portal and probes internet connectivity.
//! - [`recovery`] decides which WiFi to join and when to authenticate.
//! - [`journal`] stores bounded, redacted, cursor-paginated logs.
//! - [`update`] verifies signed release metadata and downloaded artifacts.
//! - [`ipc`] carries framed JSON over a Unix socket or Windows named pipe.

pub mod auth;
pub mod ipc;
pub mod journal;
pub mod model;
pub mod protocol;
pub mod recovery;
pub mod store;
pub mod update;
