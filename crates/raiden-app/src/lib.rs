//! Bevy desktop shell for raiden-health.
//!
//! Only this crate knows about windows, rendering and input. Safety-gate and
//! preference rules live in `raiden-domain`; versioned file I/O lives in
//! `raiden-store`.

mod app;
mod avatar;
mod font;
mod history;
mod perf;
pub mod pose;
mod screens;
mod session;
mod theme;
pub mod timing;
mod ui;
mod voice;
mod workout;

pub use app::run;
