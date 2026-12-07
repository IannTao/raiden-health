//! Live workout state: the deterministic analyzer, the current set summary and
//! the pause/guidance state consumed by the workout screen.
//!
//! The analyzer is fed from `PoseRuntime` observations on the render thread. It
//! never reads the system clock: the timestamp comes from the capture/replay
//! frame, exactly like the station self-check.

use std::time::Duration;

use bevy::prelude::*;
use raiden_pose::Pose;
use raiden_squat::{SetSummary, SquatAnalyzer, SquatConfig, SquatEvent};

use crate::pose::PoseRuntime;
use crate::screens::Screen;
use crate::session::AppSession;

/// Shared live-workout state for the workout screen.
#[derive(Resource, Debug)]
pub struct WorkoutState {
    analyzer: Option<SquatAnalyzer>,
    target_reps: u8,
    last_timestamp: Option<Duration>,
    summary: Option<SetSummary>,
    guidance: Option<String>,
    paused: bool,
    reps: u8,
    depth: f32,
}

impl Default for WorkoutState {
    fn default() -> Self {
        Self {
            analyzer: None,
            target_reps: raiden_squat::DEFAULT_TARGET_REPS,
            last_timestamp: None,
            summary: None,
            guidance: None,
            paused: false,
            reps: 0,
            depth: 0.0,
        }
    }
}

impl WorkoutState {
    /// Starts a fresh set with the configured target.
    pub fn begin(&mut self, target_reps: u8) {
        self.analyzer = Some(SquatAnalyzer::new(
            SquatConfig::default().with_target_reps(target_reps),
        ));
        self.target_reps =
            target_reps.clamp(raiden_squat::MIN_TARGET_REPS, raiden_squat::MAX_TARGET_REPS);
        self.last_timestamp = None;
        self.summary = None;
        self.guidance = None;
        self.paused = false;
        self.reps = 0;
        self.depth = 0.0;
    }

    /// Restarts an empty set with the same target.
    pub fn restart(&mut self) {
        self.begin(self.target_reps);
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn reps(&self) -> u8 {
        self.reps
    }

    pub fn target_reps(&self) -> u8 {
        self.target_reps
    }

    pub fn depth(&self) -> f32 {
        self.depth
    }

    pub fn guidance(&self) -> Option<&str> {
        self.guidance.as_deref()
    }

    pub fn summary(&self) -> Option<&SetSummary> {
        self.summary.as_ref()
    }

    /// Feeds one observation. The timestamp is the frame timestamp, so the
    /// same analyzer is used by the app and by the video benchmarks.
    pub fn advance(&mut self, timestamp: Duration, pose: Option<&Pose>) -> Vec<SquatEvent> {
        let Some(analyzer) = self.analyzer.as_mut() else {
            return Vec::new();
        };
        if self.summary.is_some() || self.last_timestamp == Some(timestamp) {
            return Vec::new();
        }
        self.last_timestamp = Some(timestamp);
        let events = analyzer.update(timestamp, pose);
        for event in &events {
            match event {
                SquatEvent::Rep(rep) => self.reps = rep.index,
                SquatEvent::Paused { guidance, .. } => {
                    self.paused = true;
                    self.guidance = Some(guidance.clone());
                }
                SquatEvent::Resumed => {
                    self.paused = false;
                    self.guidance = None;
                }
                SquatEvent::SetEnded(summary) => {
                    self.summary = Some(summary.clone());
                    self.reps = summary.reps;
                    self.paused = false;
                    self.guidance = None;
                }
            }
        }
        self.reps = analyzer.snapshot().reps;
        self.depth = analyzer.snapshot().depth;
        events
    }

    /// Ends the set early. Returns the immutable summary for the UI.
    pub fn end_set(&mut self) -> Option<SetSummary> {
        if let Some(summary) = &self.summary {
            return Some(summary.clone());
        }
        let analyzer = self.analyzer.as_mut()?;
        let summary = analyzer.end_set();
        self.summary = Some(summary.clone());
        self.reps = summary.reps;
        self.paused = false;
        self.guidance = None;
        Some(summary)
    }
}

pub struct WorkoutPlugin;

impl Plugin for WorkoutPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<WorkoutState>()
            .add_systems(OnEnter(Screen::WorkoutPreview), begin_workout)
            .add_systems(
                Update,
                advance_workout.run_if(in_state(Screen::WorkoutPreview)),
            );
    }
}

fn begin_workout(session: Res<AppSession>, mut state: ResMut<WorkoutState>) {
    if session.can_start_workout() {
        state.begin(session.preferences().target_reps());
    }
}

fn advance_workout(mut runtime: ResMut<PoseRuntime>, mut state: ResMut<WorkoutState>) {
    runtime.poll();
    let Some(observation) = runtime.observation() else {
        return;
    };
    let timestamp = observation.timestamp;
    let pose = observation.pose.clone();
    state.advance(timestamp, pose.as_ref());
}

#[cfg(test)]
mod tests {
    use super::*;
    use raiden_pose::{Keypoint, KeypointKind, Pose};

    fn standing() -> Pose {
        let mut keypoints = [Keypoint::missing(); 17];
        let set = |keypoints: &mut [Keypoint; 17], kind: KeypointKind, x: f32, y: f32| {
            keypoints[kind.coco_index()] = Keypoint::new(x, y, 0.95);
        };
        set(&mut keypoints, KeypointKind::LeftShoulder, 0.44, 0.20);
        set(&mut keypoints, KeypointKind::RightShoulder, 0.56, 0.20);
        set(&mut keypoints, KeypointKind::LeftHip, 0.44, 0.46);
        set(&mut keypoints, KeypointKind::RightHip, 0.56, 0.46);
        set(&mut keypoints, KeypointKind::LeftKnee, 0.42, 0.70);
        set(&mut keypoints, KeypointKind::RightKnee, 0.58, 0.70);
        set(&mut keypoints, KeypointKind::LeftAnkle, 0.41, 0.92);
        set(&mut keypoints, KeypointKind::RightAnkle, 0.59, 0.92);
        Pose::new(keypoints)
    }

    #[test]
    fn begin_resets_the_previous_set_and_target() {
        let mut state = WorkoutState::default();
        state.begin(8);
        assert!(state.summary().is_none());
        assert_eq!(state.target_reps(), 8);
        assert_eq!(state.reps(), 0);
        state.end_set();
        assert!(state.summary().is_some());
        state.restart();
        assert!(state.summary().is_none());
        assert_eq!(state.target_reps(), 8);
    }

    #[test]
    fn duplicate_timestamps_are_ignored() {
        let mut state = WorkoutState::default();
        state.begin(10);
        let pose = standing();
        let first = state.advance(Duration::from_millis(0), Some(&pose));
        let second = state.advance(Duration::from_millis(0), Some(&pose));
        assert_eq!(first.len(), second.len());
        assert!(second.is_empty());
    }
}
