//! Local-only persistence for raiden-health.
//!
//! The store is deliberately independent of Bevy so that restart behaviour can
//! be tested against a temporary directory without opening a window.

mod history_store;
mod session_store;

pub use history_store::{HISTORY_SCHEMA_VERSION, HistoryLoadOutcome};
pub use session_store::{
    LoadOutcome, LoadStatus, SCHEMA_VERSION, SessionSnapshot, SessionStore, StoreError,
};
