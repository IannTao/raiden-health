//! Dumps per-frame COCO-17 keypoints from a replay manifest or frame directory.
//!
//! This is the annotation tool used to build `benchmarks/squat/*.keypoints.json`
//! from a benchmark video with the bundled RTMPose model. It does not open a
//! window, a camera or the network.
//!
//! ```powershell
//! cargo run -p raiden-app --example pose_dump -- --source benchmarks/squat/standard.frames.json --out target/standard.keypoints.json
//! ```

use std::path::PathBuf;
use std::time::Duration;

use raiden_app::pose::engine::{PoseEngine, default_model_path, has_required_body};
use raiden_pose::camera::{CameraSource, VideoFileCameraSource};
use raiden_pose::{KeypointKind, Pose};
use serde::Serialize;

#[derive(Serialize)]
struct Dump {
    frames: Vec<DumpFrame>,
}

#[derive(Serialize)]
struct DumpFrame {
    timestamp_ms: u64,
    width: u32,
    height: u32,
    keypoints: Vec<DumpKeypoint>,
}

#[derive(Serialize)]
struct DumpKeypoint {
    x: f32,
    y: f32,
    confidence: f32,
}

fn main() {
    let options = Options::from_args();
    let mut source = VideoFileCameraSource::open(&options.source).expect("open replay source");
    let model = default_model_path().expect("bundled pose model");
    let mut engine = PoseEngine::load(&model).expect("load pose model");
    let mut frames = Vec::new();

    loop {
        let frame = match source.next_frame() {
            Ok(frame) => frame,
            Err(raiden_pose::CameraError::EndOfStream) => break,
            Err(error) => panic!("replay failed: {error}"),
        };
        let pose = engine
            .estimate(&frame.rgb, frame.width, frame.height)
            .expect("inference");
        let pose = has_required_body(&pose, 0.10).then_some(pose);
        frames.push(DumpFrame {
            timestamp_ms: duration_ms(frame.timestamp),
            width: frame.width,
            height: frame.height,
            keypoints: pose.as_ref().map(keypoints).unwrap_or_default(),
        });
    }

    let count = frames.len();
    let text = serde_json::to_string_pretty(&Dump { frames }).expect("serialise keypoints");
    if let Some(parent) = options.out.parent() {
        std::fs::create_dir_all(parent).expect("create output directory");
    }
    std::fs::write(&options.out, text).expect("write keypoint dump");
    println!("wrote {count} frames to {}", options.out.display());
}

fn keypoints(pose: &Pose) -> Vec<DumpKeypoint> {
    KeypointKind::ALL
        .iter()
        .map(|kind| {
            let keypoint = pose.get(*kind);
            DumpKeypoint {
                x: keypoint.x,
                y: keypoint.y,
                confidence: keypoint.confidence,
            }
        })
        .collect()
}

fn duration_ms(duration: Duration) -> u64 {
    duration.as_millis().min(u128::from(u64::MAX)) as u64
}

struct Options {
    source: PathBuf,
    out: PathBuf,
}

impl Options {
    fn from_args() -> Self {
        let mut source = None;
        let mut out = None;
        let mut args = std::env::args().skip(1);
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--source" => source = args.next().map(PathBuf::from),
                "--out" => out = args.next().map(PathBuf::from),
                "--help" | "-h" => {
                    println!("pose_dump --source <manifest|directory> --out <keypoints.json>");
                    std::process::exit(0);
                }
                other => eprintln!("ignoring unknown argument {other}"),
            }
        }
        Self {
            source: source.expect("--source is required"),
            out: out.expect("--out is required"),
        }
    }
}
