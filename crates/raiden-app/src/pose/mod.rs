//! Camera capture and offline pose inference wiring.
//!
//! Pure decisions live in `raiden-pose`; this module supplies the Windows
//! camera backend, the ONNX Runtime session and the two background workers.

pub mod camera_windows;
pub mod engine;
pub mod worker;

use bevy::prelude::*;

use crate::screens::Screen;

pub use worker::{CameraState, ModelState, PoseRuntime, PreviewFrame};

pub struct PosePlugin;

impl Plugin for PosePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PoseRuntime>()
            .add_systems(OnEnter(Screen::StationCheck), start_pipeline)
            .add_systems(OnExit(Screen::StationCheck), stop_pipeline);
    }
}

fn start_pipeline(mut runtime: ResMut<PoseRuntime>) {
    runtime.start();
}

fn stop_pipeline(mut runtime: ResMut<PoseRuntime>) {
    runtime.stop();
}
