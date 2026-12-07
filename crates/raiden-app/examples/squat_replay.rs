//! Replays a committed keypoint dump through the deterministic squat analyzer.
//!
//! ```powershell
//! cargo run -p raiden-app --example squat_replay -- benchmarks/squat/standard.keypoints.json
//! ```

use std::path::PathBuf;

use raiden_pose::{Keypoint, Pose};
use raiden_squat::{SquatAnalyzer, SquatConfig, SquatEvent};
use serde::Deserialize;

#[derive(Deserialize)]
struct Dump {
    frames: Vec<DumpFrame>,
}

#[derive(Deserialize)]
struct DumpFrame {
    timestamp_ms: u64,
    keypoints: Vec<DumpKeypoint>,
}

#[derive(Deserialize)]
struct DumpKeypoint {
    x: f32,
    y: f32,
    confidence: f32,
}

fn main() {
    let path = PathBuf::from(
        std::env::args()
            .nth(1)
            .expect("usage: squat_replay <keypoints.json> [target_reps]"),
    );
    let target: u8 = std::env::args()
        .nth(2)
        .and_then(|value| value.parse().ok())
        .unwrap_or(10);
    let text = std::fs::read_to_string(&path).expect("read keypoint dump");
    let dump: Dump = serde_json::from_str(&text).expect("parse keypoint dump");
    let mut analyzer = SquatAnalyzer::new(SquatConfig::default().with_target_reps(target));
    let mut pauses = 0;
    for frame in dump.frames {
        let pose = (!frame.keypoints.is_empty()).then(|| {
            let mut keypoints = [Keypoint::missing(); 17];
            for (slot, keypoint) in keypoints.iter_mut().zip(&frame.keypoints) {
                *slot = Keypoint::new(keypoint.x, keypoint.y, keypoint.confidence);
            }
            Pose::new(keypoints)
        });
        for event in analyzer.update(
            std::time::Duration::from_millis(frame.timestamp_ms),
            pose.as_ref(),
        ) {
            match &event {
                SquatEvent::Rep(rep) => println!(
                    "rep {} t={:.2}s depth={:.2} ratio={:.2} descent={:.2}s ascent={:.2}s",
                    rep.index,
                    rep.completed_at.as_secs_f32(),
                    rep.depth,
                    rep.knee_ankle_ratio,
                    rep.descent.as_secs_f32(),
                    rep.ascent.as_secs_f32()
                ),
                SquatEvent::Paused { .. } => {
                    pauses += 1;
                    println!("paused at t={:.2}s", analyzer.snapshot().depth);
                }
                SquatEvent::Resumed => println!("resumed"),
                SquatEvent::Attempt(attempt) => println!(
                    "attempt {} t={:.2}s counted={} depth={:.2} fast={} knee_in={} depth_low={}",
                    attempt.index,
                    attempt.completed_at.as_secs_f32(),
                    attempt.counted,
                    attempt.depth,
                    attempt.fast_descent,
                    attempt.knee_inward,
                    attempt.depth_insufficient
                ),
                SquatEvent::SetEnded(summary) => {
                    println!(
                        "set ended: {:?} reps={} target={}",
                        summary.reason, summary.reps, summary.target_reps
                    );
                }
            }
        }
    }
    let summary = analyzer.end_set();
    println!(
        "summary reps={} pauses={} depth={}/{} valgus={} tempo_fast={}",
        summary.reps,
        pauses,
        summary.depth.sufficient,
        summary.depth.reps,
        summary.valgus.tendency_reps,
        summary.tempo.fast_descent_reps
    );
    for line in &summary.advice {
        println!("- {line}");
    }
}
