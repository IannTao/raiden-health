//! Bevy desktop shell for raiden-health.
//!
//! Only this crate knows about windows, rendering and input. Safety-gate and
//! preference rules live in `raiden-domain`; versioned file I/O lives in
//! `raiden-store`.

mod app;
mod avatar;
mod beat;
mod companion;
mod custom_exercises;
mod data_backup;
mod demo_only;
mod exercise_catalog;
mod font;
mod history;
mod history_export;
mod history_view;
mod home_data;
mod home_status;
mod hud;
mod motion_import;
mod onboarding;
mod perf;
mod plan_state;
mod plan_view;
pub mod pose;
mod quick_start;
mod safety_copy;
mod screens;
mod scroll;
mod session;
mod settings_license;
mod theme;
pub mod timing;
mod ui;
mod video_import;
mod voice;
mod workout;
mod workout_layout;

pub use app::run;
