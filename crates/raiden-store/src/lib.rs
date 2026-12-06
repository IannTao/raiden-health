//! Local-only persistence for raiden-health.
//!
//! The store is deliberately independent of Bevy so that restart behaviour can
//! be tested against a temporary directory without opening a window.

mod session_store;

pub use session_store::{
    LoadOutcome, LoadStatus, SCHEMA_VERSION, SessionSnapshot, SessionStore, StoreError,
};
