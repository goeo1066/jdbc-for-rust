//! JDBC sessions backed by a separately supervised Java worker.
//!
//! All database operations block: move a session to your application's worker
//! thread. Only [`CancelHandle`] is intended for concurrent control calls.
#![forbid(unsafe_code)]
#![doc = include_str!("../README.md")]
mod protocol;
mod session;
mod types;
pub use session::{CancelHandle, Session, validate_single_statement, validate_statement};
pub use types::*;
