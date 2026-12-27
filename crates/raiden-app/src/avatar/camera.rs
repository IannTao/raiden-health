//! Orbit camera used by the 3D demonstration.
//!
//! The camera never loads anything: it simply orbits a fixed target. Front and
//! side presets snap the yaw, while left-drag and the wheel adjust yaw, pitch
//! and distance. UI buttons report `Hovered`, so dragging over the controls
//! does not spin the model.

use std::f32::consts::FRAC_PI_2;

use bevy::core_pipeline::prepass::{DepthPrepass, NormalPrepass};
use bevy::core_pipeline::tonemapping::Tonemapping;
use bevy::input::mouse::{AccumulatedMouseMotion, AccumulatedMouseScroll};
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui_widgets::Button;
use bevy_hoyo_npr::{AnimeCameraPreset, AnimeQualityPreset};

use crate::screens::{Screen, in_3d_stage};

/// Vertical framing target at chest height.
const FOCUS: Vec3 = Vec3::new(0.0, 1.02, 0.0);
const MIN_DISTANCE: f32 = 1.8;
const MAX_DISTANCE: f32 = 6.5;
const MIN_PITCH: f32 = -0.18;
const MAX_PITCH: f32 = 1.15;
/// Preset pitch and distance shared by 正面 / 侧面 / 前斜 45°.
const PRESET_PITCH: f32 = 0.12;
const DEFAULT_DISTANCE: f32 = 3.55;

/// One-click camera presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CameraPreset {
    /// Facing the character from the front, slightly above eye level.
    #[default]
    Front,
    /// Looking at the character's side profile.
    Side,
    /// Front-oblique 45°, the angle the station check recommends.
    FrontOblique,
    /// The user has orbited away from a preset.
    Free,
}

/// Orbit state, reset every time the demonstration screen opens.
#[derive(Resource, Debug, Clone)]
pub struct OrbitCamera {
    yaw: f32,
    pitch: f32,
    distance: f32,
    preset: CameraPreset,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: PRESET_PITCH,
            distance: DEFAULT_DISTANCE,
            preset: CameraPreset::Front,
        }
    }
}

impl OrbitCamera {
    /// The currently selected preset (or `Free` after a manual drag).
    pub fn preset(&self) -> CameraPreset {
        self.preset
    }

    /// Snaps to a preset view without changing the zoom level.
    pub fn set_preset(&mut self, preset: CameraPreset) {
        match preset {
            CameraPreset::Front => {
                self.yaw = 0.0;
                self.pitch = PRESET_PITCH;
            }
            CameraPreset::Side => {
                self.yaw = FRAC_PI_2;
                self.pitch = PRESET_PITCH;
            }
            CameraPreset::FrontOblique => {
                self.yaw = FRAC_PI_2 / 2.0;
                self.pitch = PRESET_PITCH;
            }
            CameraPreset::Free => {}
        }
        if preset != CameraPreset::Free {
            self.preset = preset;
        }
    }

    /// 视角复位: back to the default front view, pitch and zoom.
    pub fn reset_view(&mut self) {
        *self = Self::default();
    }

    fn orbit(&mut self, delta: Vec2) {
        if delta == Vec2::ZERO {
            return;
        }
        self.yaw -= delta.x * 0.006;
        self.pitch = (self.pitch + delta.y * 0.006).clamp(MIN_PITCH, MAX_PITCH);
        self.preset = CameraPreset::Free;
    }

    fn zoom(&mut self, amount: f32) {
        if amount == 0.0 {
            return;
        }
        self.distance = (self.distance * (-amount * 0.12).exp()).clamp(MIN_DISTANCE, MAX_DISTANCE);
    }

    /// World-space camera transform for the current orbit.
    pub fn camera_transform(&self) -> Transform {
        let horizontal = self.distance * self.pitch.cos();
        let position = FOCUS
            + Vec3::new(
                horizontal * self.yaw.sin(),
                self.distance * self.pitch.sin(),
                horizontal * self.yaw.cos(),
            );
        Transform::from_translation(position).looking_at(FOCUS, Vec3::Y)
    }
}

/// Marker for the demonstration camera so it can be found and despawned.
#[derive(Component)]
pub struct DemoCamera;

pub fn plugin(app: &mut App) {
    app.init_resource::<OrbitCamera>()
        .add_systems(Update, drive_camera.run_if(in_3d_stage))
        .add_systems(Update, remove_stale_2d_camera.run_if(in_3d_stage));
}

/// Preset shared by every 3D stage camera.
fn stage_camera_preset() -> AnimeCameraPreset {
    AnimeCameraPreset {
        // Close-up demonstration: contact shadows show diagonal
        // self-shadow streaks on faces/boxes; keep them off here.
        enable_contact_shadows: false,
        // The depth-edge-light shader bit is disabled globally in
        // `avatar::npr::plugin`; keep the preset component in sync.
        enable_depth_edge_light: false,
        ..Default::default()
    }
}

/// Spawns the 3D camera. The caller despawns the 2D camera first and passes
/// the page it belongs to so the camera is cleaned up on that page's exit.
pub fn spawn_camera(commands: &mut Commands, orbit: &OrbitCamera, screen: Screen) {
    commands.spawn((
        Camera3d::default(),
        Msaa::Off,
        Tonemapping::Linear,
        DepthPrepass,
        NormalPrepass,
        stage_camera_preset(),
        AnimeQualityPreset::PcHigh,
        orbit.camera_transform(),
        DemoCamera,
        DespawnOnExit(screen),
    ));
}

fn remove_stale_2d_camera(mut commands: Commands, cameras: Query<Entity, With<Camera2d>>) {
    for entity in &cameras {
        commands.entity(entity).despawn();
    }
}

/// Despawns the 2D UI camera while the 3D demonstration is visible.
pub fn hide_2d_camera(commands: &mut Commands, cameras: &Query<Entity, With<Camera2d>>) {
    for entity in cameras {
        commands.entity(entity).despawn();
    }
}

/// Re-creates the 2D camera when returning to the menu screens.
pub fn restore_2d_camera(commands: &mut Commands, cameras: &Query<Entity, With<Camera2d>>) {
    if cameras.is_empty() {
        commands.spawn((Camera2d, IsDefaultUiCamera));
    }
}

fn drive_camera(
    mouse_buttons: Res<ButtonInput<MouseButton>>,
    motion: Res<AccumulatedMouseMotion>,
    scroll: Res<AccumulatedMouseScroll>,
    buttons: Query<&Hovered, With<Button>>,
    mut orbit: ResMut<OrbitCamera>,
    mut cameras: Query<&mut Transform, With<DemoCamera>>,
) {
    let pointer_over_controls = buttons.iter().any(Hovered::get);
    if mouse_buttons.pressed(MouseButton::Left) && !pointer_over_controls {
        orbit.orbit(motion.delta);
    }
    orbit.zoom(scroll.delta.y);

    for mut transform in &mut cameras {
        *transform = orbit.camera_transform();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets_snap_yaw_and_keep_zoom() {
        let mut camera = OrbitCamera {
            yaw: 1.3,
            pitch: 0.7,
            distance: 5.0,
            preset: CameraPreset::Free,
        };
        camera.set_preset(CameraPreset::Front);
        assert_eq!(camera.yaw, 0.0);
        assert_eq!(camera.preset(), CameraPreset::Front);
        assert_eq!(camera.distance, 5.0);

        camera.set_preset(CameraPreset::Side);
        assert!((camera.yaw - FRAC_PI_2).abs() < f32::EPSILON);
        assert_eq!(camera.preset(), CameraPreset::Side);
    }

    #[test]
    fn dragging_changes_yaw_pitch_and_marks_free() {
        let mut camera = OrbitCamera::default();
        camera.orbit(Vec2::new(10.0, 10.0));
        assert!(camera.yaw < 0.0);
        assert!(camera.pitch > 0.12);
        assert_eq!(camera.preset(), CameraPreset::Free);
    }

    #[test]
    fn pitch_and_distance_stay_within_limits() {
        let mut camera = OrbitCamera::default();
        camera.orbit(Vec2::new(0.0, 10_000.0));
        assert!(camera.pitch <= MAX_PITCH);
        camera.zoom(1000.0);
        assert!(camera.distance >= MIN_DISTANCE);
        camera.zoom(-1000.0);
        assert!(camera.distance <= MAX_DISTANCE);
    }

    #[test]
    fn camera_looks_at_the_character_from_the_front() {
        let mut camera = OrbitCamera::default();
        camera.set_preset(CameraPreset::Front);
        let transform = camera.camera_transform();
        assert!(transform.translation.z > 2.0);
        assert!(transform.forward().z < -0.9);
    }

    #[test]
    fn the_front_oblique_preset_sits_at_forty_five_degrees() {
        let mut camera = OrbitCamera::default();
        camera.set_preset(CameraPreset::FrontOblique);
        assert_eq!(camera.preset(), CameraPreset::FrontOblique);
        assert!((camera.yaw - FRAC_PI_2 / 2.0).abs() < f32::EPSILON);
        assert!((camera.pitch - PRESET_PITCH).abs() < f32::EPSILON);
        let transform = camera.camera_transform();
        // Both the front and the side direction are visible from this angle.
        assert!(transform.translation.z > 0.5);
        assert!(transform.translation.x > 0.5);
    }

    #[test]
    fn camera_preset_keeps_depth_edge_light_disabled() {
        assert!(!stage_camera_preset().enable_depth_edge_light);
    }

    #[test]
    fn resetting_the_view_returns_to_the_front_preset_and_default_zoom() {
        let mut camera = OrbitCamera::default();
        camera.set_preset(CameraPreset::Side);
        camera.orbit(Vec2::new(120.0, 60.0));
        camera.zoom(12.0);
        assert_eq!(camera.preset(), CameraPreset::Free);
        camera.reset_view();
        assert_eq!(camera.preset(), CameraPreset::Front);
        assert_eq!(camera.yaw, 0.0);
        assert!((camera.pitch - PRESET_PITCH).abs() < f32::EPSILON);
        assert!((camera.distance - DEFAULT_DISTANCE).abs() < f32::EPSILON);
    }
}
