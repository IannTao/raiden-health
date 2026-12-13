//! Automated acceptance for the v1 reverse-lunge analyzer (#43).
//!
//! Each benchmark is a real `VideoFileCameraSource` frame sequence plus a
//! committed keypoint annotation and a human annotation of the expected rep
//! count, pause count and three summary directions. The `standard` benchmark
//! is the real public-domain source; the other four are boundary supplements
//! derived from the same frames (a lower range of motion, an inward front knee,
//! compressed tempo, and a >2 s occlusion).
//!
//! The test replays every frame (so video/manifest integrity, ordering and
//! timestamps are checked), feeds the annotated keypoints to the deterministic
//! analyzer, and asserts:
//!
//! - effective rep error is at most ±1 per set;
//! - the occlusion benchmark pauses exactly once and resumes;
//! - at least 80% of the 15 depth/knee/tempo directions match the human
//!   annotation;
//! - the same input produces an identical summary on a second run;
//! - the three advice strings never contain absolute or medical wording.

use std::path::Path;
use std::time::Duration;

use raiden_exercise::reverse_lunge::{self, ReverseLungeConfig};
use raiden_exercise::{ExerciseEvent, SetSummary};
use raiden_pose::camera::{CameraError, CameraSource, VideoFileCameraSource};
use raiden_pose::{Keypoint, Pose};
use serde::Deserialize;

const BENCHMARKS: [&str; 5] = ["standard", "shallow", "valgus", "fast", "occlusion"];

#[derive(Debug, Deserialize)]
struct Annotation {
    name: String,
    #[allow(dead_code, reason = "基准素材说明只供人工核对，测试不读取")]
    description: String,
    #[allow(dead_code, reason = "合成标记只供人工核对，测试不读取")]
    synthetic: bool,
    target_reps: u8,
    expected: Expected,
}

#[derive(Debug, Deserialize)]
struct Expected {
    reps: u8,
    pauses: u32,
    depth: String,
    valgus: String,
    tempo: String,
}

#[derive(Debug, Deserialize)]
struct KeypointDump {
    frames: Vec<KeypointFrame>,
}

#[derive(Debug, Deserialize)]
struct KeypointFrame {
    timestamp_ms: u64,
    #[serde(default)]
    keypoints: Vec<DumpKeypoint>,
}

#[derive(Debug, Deserialize)]
struct DumpKeypoint {
    x: f32,
    y: f32,
    confidence: f32,
}

#[test]
fn reverse_lunge_benchmarks_match_the_human_annotations() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut direction_matches = 0u32;
    let mut direction_total = 0u32;

    for name in BENCHMARKS {
        let annotation = read_json::<Annotation>(
            &root.join(format!("benchmarks/reverse_lunge/{name}.annotation.json")),
        );
        assert_eq!(annotation.name, name);
        let keypoints = read_json::<KeypointDump>(
            &root.join(format!("benchmarks/reverse_lunge/{name}.keypoints.json")),
        );
        let mut source = VideoFileCameraSource::open(
            root.join(format!("benchmarks/reverse_lunge/{name}.frames.json")),
        )
        .unwrap_or_else(|error| panic!("{name}: cannot open manifest: {error}"));

        let mut analyzer = reverse_lunge::create_analyzer(annotation.target_reps);
        let mut pauses = 0u32;
        let mut resumed = 0u32;
        let mut last_timestamp = None;

        for frame in &keypoints.frames {
            let video = source
                .next_frame()
                .unwrap_or_else(|error| panic!("{name}: replay failed: {error}"));
            assert_eq!(
                video.timestamp,
                Duration::from_millis(frame.timestamp_ms),
                "{name}: manifest and keypoint timestamps must agree"
            );
            if let Some(previous) = last_timestamp {
                assert!(
                    video.timestamp > previous,
                    "{name}: timestamps must strictly increase"
                );
            }
            last_timestamp = Some(video.timestamp);

            let pose = pose_from(&frame.keypoints);
            for event in analyzer.push_frame(video.timestamp, pose.as_ref()) {
                match event {
                    ExerciseEvent::Paused { guidance } => {
                        pauses += 1;
                        assert!(
                            guidance.contains("计数已暂停"),
                            "{name}: pause must carry one station guidance line"
                        );
                    }
                    ExerciseEvent::Resumed => resumed += 1,
                    ExerciseEvent::Attempt(_)
                    | ExerciseEvent::Rep(_)
                    | ExerciseEvent::SetEnded(_) => {}
                }
            }
        }
        assert_eq!(
            source.next_frame(),
            Err(CameraError::EndOfStream),
            "{name}: every benchmark frame must be consumed exactly once"
        );

        let summary = analyzer.finish_set();
        let rep_error = summary.reps.abs_diff(annotation.expected.reps);
        assert!(
            rep_error <= 1,
            "{name}: expected {} reps ±1, got {}",
            annotation.expected.reps,
            summary.reps
        );
        assert_eq!(
            pauses, annotation.expected.pauses,
            "{name}: pause count mismatch"
        );
        if annotation.expected.pauses > 0 {
            assert_eq!(
                resumed, annotation.expected.pauses,
                "{name}: a pause must be followed by a resume"
            );
        }

        let depth = depth_direction(&summary);
        let valgus = valgus_direction(&summary);
        let tempo = tempo_direction(&summary);
        for (kind, actual, expected) in [
            ("depth", depth, annotation.expected.depth.as_str()),
            ("valgus", valgus, annotation.expected.valgus.as_str()),
            ("tempo", tempo, annotation.expected.tempo.as_str()),
        ] {
            direction_total += 1;
            if actual == expected {
                direction_matches += 1;
            } else {
                eprintln!("{name}: {kind} expected {expected}, got {actual}");
            }
        }

        for advice in &summary.advice {
            assert!(
                !advice.contains("标准")
                    && !advice.contains("错误")
                    && !advice.contains("不达标")
                    && !advice.contains("医疗")
                    && !advice.contains("诊断")
                    && !advice.contains("治疗"),
                "{name}: advice contains absolute/medical wording: {advice}"
            );
        }
        assert_eq!(
            summary.advice.len(),
            3,
            "{name}: exactly three advice lines"
        );

        // The same input must produce a byte-for-byte identical summary.
        let mut replay = reverse_lunge::create_analyzer(annotation.target_reps);
        for frame in &keypoints.frames {
            replay.push_frame(
                Duration::from_millis(frame.timestamp_ms),
                pose_from(&frame.keypoints).as_ref(),
            );
        }
        assert_eq!(replay.finish_set(), summary, "{name}: repeated run differs");

        println!(
            "benchmark={name} reps={} pauses={pauses} depth={depth} valgus={valgus} tempo={tempo} metrics=[{:.2},{:.2},{:.2}] phase={:?}",
            summary.reps,
            summary.metrics[0].value,
            summary.metrics[1].value,
            summary.metrics[2].value,
            summary.average_phase_seconds
        );
    }

    let agreement = direction_matches as f32 / direction_total as f32;
    println!(
        "direction agreement {direction_matches}/{direction_total} = {:.1}%",
        agreement * 100.0
    );
    assert!(
        agreement >= 0.8,
        "summary direction agreement {agreement:.2} is below 80%"
    );
}

#[test]
fn the_analyzer_is_clamped_to_the_product_rep_range() {
    assert_eq!(
        ReverseLungeConfig::default()
            .with_target_reps(2)
            .target_reps,
        8
    );
    assert_eq!(
        ReverseLungeConfig::default()
            .with_target_reps(30)
            .target_reps,
        12
    );
}

fn read_json<T: for<'de> Deserialize<'de>>(path: &Path) -> T {
    let text = std::fs::read_to_string(path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("cannot parse {}: {error}", path.display()))
}

fn pose_from(keypoints: &[DumpKeypoint]) -> Option<Pose> {
    if keypoints.len() != 17 {
        return None;
    }
    let mut pose = [Keypoint::missing(); 17];
    for (slot, keypoint) in pose.iter_mut().zip(keypoints) {
        *slot = Keypoint::new(keypoint.x, keypoint.y, keypoint.confidence);
    }
    Some(Pose::new(pose))
}

fn depth_direction(summary: &SetSummary) -> &'static str {
    if summary.metrics[0].value >= 0.8 {
        "complete"
    } else {
        "incomplete"
    }
}

fn valgus_direction(summary: &SetSummary) -> &'static str {
    if summary.reps == 0 || summary.metrics[1].value == 0.0 {
        "stable"
    } else {
        "tendency"
    }
}

fn tempo_direction(summary: &SetSummary) -> &'static str {
    if summary.metrics[2].value == 0.0 {
        "steady"
    } else {
        "fast"
    }
}
