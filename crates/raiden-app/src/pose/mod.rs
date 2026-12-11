//! Camera capture and offline pose inference wiring.
//!
//! Pure decisions live in `raiden-pose`; this module supplies the Windows
//! camera backend, the ONNX Runtime session and the two background workers.

pub mod camera_windows;
pub mod devices;
pub mod engine;
pub mod worker;

use bevy::prelude::*;

use crate::screens::Screen;
use crate::session::AppSession;
use crate::workout::WorkoutState;

pub use worker::{CameraState, ModelState, Observation, PipelineStatus, PoseRuntime, PreviewFrame};

pub struct PosePlugin;

impl Plugin for PosePlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<PoseRuntime>()
            .add_systems(OnEnter(Screen::StationCheck), start_pipeline)
            // The live workout continues on the same capture/inference workers,
            // so the user does not lose the station lock when entering it.
            .add_systems(OnEnter(Screen::WorkoutPreview), start_pipeline_if_stopped)
            .add_systems(OnEnter(Screen::Home), stop_pipeline)
            .add_systems(OnEnter(Screen::Demonstration), stop_pipeline)
            .add_systems(OnEnter(Screen::SafetyGate), stop_pipeline)
            // The settings camera group owns a capture-only preview; leaving
            // the page must always release it, including when navigating to a
            // page that does not stop the pipeline on entry.
            .add_systems(OnExit(Screen::Settings), stop_pipeline)
            // Companion mode must never use the camera; mirroring is a live
            // preference that flips the current preview without a restart.
            .add_systems(
                Update,
                (stop_pipeline_in_companion_mode, sync_camera_mirror),
            );
    }
}

/// `demo_only` (#30) must never open or keep the camera: the companion is
/// manual and its record carries no posture metrics. This also covers the
/// screen-entry ordering where `prepare_*` initialises the flow after the
/// pipeline's `OnEnter` system ran.
fn stop_pipeline_in_companion_mode(state: Res<WorkoutState>, mut runtime: ResMut<PoseRuntime>) {
    if state.is_demo_only() && runtime.is_running() {
        runtime.stop();
    }
}

fn start_pipeline(
    session: Res<AppSession>,
    state: Res<WorkoutState>,
    mut runtime: ResMut<PoseRuntime>,
) {
    if state.is_demo_only() {
        return;
    }
    runtime.set_device(session.camera_device_id().map(str::to_string));
    runtime.set_mirror(session.camera_mirror());
    runtime.start();
}

fn start_pipeline_if_stopped(
    session: Res<AppSession>,
    state: Res<WorkoutState>,
    mut runtime: ResMut<PoseRuntime>,
) {
    if state.is_demo_only() {
        return;
    }
    runtime.set_device(session.camera_device_id().map(str::to_string));
    runtime.set_mirror(session.camera_mirror());
    runtime.start_if_stopped();
}

fn sync_camera_mirror(session: Res<AppSession>, mut runtime: ResMut<PoseRuntime>) {
    if session.is_changed() {
        runtime.set_mirror(session.camera_mirror());
    }
}

fn stop_pipeline(mut runtime: ResMut<PoseRuntime>) {
    runtime.stop();
}
