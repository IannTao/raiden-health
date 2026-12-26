//! Low-noise performance sampling shared by the demonstration, station and
//! workout screens.
//!
//! The HUD already shows these numbers; this module also writes one line every
//! five seconds so the acceptance record can quote machine-readable evidence
//! without taking screenshots or adding a debugger.

use bevy::prelude::*;

use crate::avatar::{FpsMeter, SpringBoneMetrics};
use crate::pose::PoseRuntime;
use crate::screens::Screen;
use crate::voice::VoiceRuntime;

/// How often a performance line is written.
const LOG_INTERVAL_SECONDS: f32 = 5.0;

pub struct PerfPlugin;

impl Plugin for PerfPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, log_performance);
    }
}

fn log_performance(
    time: Res<Time>,
    screen: Res<State<Screen>>,
    fps: Res<FpsMeter>,
    pose: Res<PoseRuntime>,
    voice: Res<VoiceRuntime>,
    spring: Res<SpringBoneMetrics>,
    mut accumulator: Local<f32>,
) {
    if !matches!(
        screen.get(),
        Screen::ExerciseDetail
            | Screen::VideoImport
            | Screen::Demonstration
            | Screen::StationCheck
            | Screen::WorkoutPreview
            | Screen::Rest
    ) {
        *accumulator = 0.0;
        return;
    }
    *accumulator += time.delta_secs();
    if *accumulator < LOG_INTERVAL_SECONDS {
        return;
    }
    *accumulator = 0.0;

    let status = pose.status();
    let frame_latency = pose
        .observation()
        .map(|observation| observation.latency_ms)
        .unwrap_or(0.0);
    let cue_latency = voice
        .last_live_latency_ms()
        .map(|milliseconds| format!("{milliseconds:.0} ms"))
        .unwrap_or_else(|| "—".to_string());
    let screen_state = *screen.get();
    let screen = match screen_state {
        Screen::ExerciseDetail => "动作详情",
        Screen::VideoImport => "视频导入",
        Screen::Demonstration => "示范",
        Screen::StationCheck => "站位",
        Screen::WorkoutPreview => "跟练",
        Screen::Rest => "休息",
        _ => "其他",
    };
    let spring_suffix = if spring.joint_count > 0
        && matches!(
            screen_state,
            Screen::ExerciseDetail
                | Screen::VideoImport
                | Screen::Demonstration
                | Screen::WorkoutPreview
        ) {
        format!(
            " · 弹簧骨 {:.2} ms / {} 关节（{} 条链）",
            spring.smoothed_update_ms, spring.joint_count, spring.chain_count
        )
    } else {
        String::new()
    };
    info!(
        "性能采样：{screen} · 平滑 {} FPS · 采集 {:.1} FPS · 姿态推理 {:.1} FPS · 单帧 {:.0} ms · 最近提示延迟 {cue_latency}{spring_suffix}",
        fps.frames_per_second(),
        status.capture_fps,
        status.inference_fps,
        frame_latency
    );
}
