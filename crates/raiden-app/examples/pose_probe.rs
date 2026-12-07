//! Developer probe for the offline pose pipeline.
//!
//! Captures real camera frames (or replays a benchmark video / injected fault),
//! runs the bundled RTMPose model on the same background contract as the app,
//! feeds the station self-check and writes an annotated JPEG plus a machine
//! readable summary. It does not open a Bevy window.
//!
//! ```powershell
//! cargo run -p raiden-app --example pose_probe -- --frames 150 --save-dir target/pose-probe
//! cargo run -p raiden-app --example pose_probe -- --source video:benchmarks/videos/clip.y4m --frames 120
//! cargo run -p raiden-app --example pose_probe -- --source fault:no-camera
//! ```

use std::path::PathBuf;
use std::time::{Duration, Instant};

use image::{Rgb, RgbImage};
use raiden_app::pose::camera_windows;
use raiden_app::pose::engine::{PoseEngine, default_model_path, has_required_body};
use raiden_pose::camera::{CameraError, CameraSource, FaultyCameraSource, VideoFileCameraSource};
use raiden_pose::keypoint::KeypointKind;
use raiden_pose::station::{StationCheck, StationState};
use raiden_pose::{Keypoint, Pose};

fn main() {
    let options = Options::from_args();
    let source: Box<dyn CameraSource> = match options.source.as_deref() {
        Some(value) if value.starts_with("fault:") => {
            Box::new(FaultyCameraSource::new(match value {
                "fault:no-camera" => CameraError::NoCamera,
                "fault:permission-denied" => CameraError::PermissionDenied {
                    detail: "probe 注入".to_string(),
                },
                other => CameraError::OpenFailed {
                    detail: other.to_string(),
                },
            }))
        }
        Some(value) if value.starts_with("video:") => {
            Box::new(VideoFileCameraSource::open_realtime(&value[6..], true).expect("open video"))
        }
        _ => camera_windows::from_environment().expect("open camera"),
    };

    let model_path = default_model_path().expect("bundled pose model");
    println!("model={} source={}", model_path.display(), source.label());
    let mut engine = PoseEngine::load(&model_path).expect("load pose model");
    let mut check = StationCheck::default();
    check.reset();
    let mut source = source;

    let mut inference_times = Vec::new();
    let mut unlocked_at = None;
    let started = Instant::now();

    for index in 0..options.frames {
        let frame = match source.next_frame() {
            Ok(frame) => frame,
            Err(error) => {
                println!(
                    "camera_error code={} message={} guidance={}",
                    error.code(),
                    error.message_zh(),
                    error.guidance_zh()
                );
                break;
            }
        };
        let infer_started = Instant::now();
        let pose = engine
            .estimate(&frame.rgb, frame.width, frame.height)
            .expect("inference");
        let latency = infer_started.elapsed();
        inference_times.push(latency);

        let pose = has_required_body(&pose, 0.10).then_some(pose);
        let snapshot = check.update(frame.timestamp, pose.as_ref());
        if snapshot.is_ready() && unlocked_at.is_none() {
            unlocked_at = Some(frame.timestamp);
            println!("UNLOCKED at t={:.3}s", frame.timestamp.as_secs_f32());
        }
        if index % 10 == 0 {
            println!(
                "frame={index} t={:.3}s latency={:.1}ms visible={}/8 state={:?}",
                frame.timestamp.as_secs_f32(),
                latency.as_secs_f32() * 1000.0,
                snapshot.visible_required,
                snapshot.state
            );
        }
        if let Some(directory) = &options.save_dir
            && (unlocked_at.is_some() && index % 15 == 0 || index + 1 == options.frames)
        {
            std::fs::create_dir_all(directory).expect("create save dir");
            if let Some(pose) = &pose {
                save_annotated(directory, index, &frame, pose);
            }
        }
    }

    let elapsed = started.elapsed().as_secs_f32();
    let mean = mean(&inference_times);
    let p95 = percentile(&inference_times, 0.95);
    let mean_fps = if mean.is_zero() {
        0.0
    } else {
        1.0 / mean.as_secs_f32()
    };
    println!(
        "SUMMARY frames={} elapsed={elapsed:.2}s mean_inference_fps={mean_fps:.1} mean_latency_ms={:.1} p95_latency_ms={:.1} unlocked={} unlocked_at={}",
        inference_times.len(),
        mean.as_secs_f32() * 1000.0,
        p95.as_secs_f32() * 1000.0,
        unlocked_at.is_some(),
        unlocked_at
            .map(|timestamp| format!("{:.3}s", timestamp.as_secs_f32()))
            .unwrap_or_else(|| "-".to_string())
    );
    match &check.state() {
        StationState::Ready { yaw_degrees } => {
            println!("final_state=ready yaw={yaw_degrees:.1}");
        }
        other => println!("final_state={other:?}"),
    }

    if options.save_dir.is_none() {
        println!("hint: pass --save-dir target/pose-probe to write annotated evidence frames");
    }
}

struct Options {
    frames: usize,
    source: Option<String>,
    save_dir: Option<PathBuf>,
}

impl Options {
    fn from_args() -> Self {
        let mut options = Self {
            frames: 120,
            source: None,
            save_dir: None,
        };
        let mut args = std::env::args().skip(1);
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--frames" => {
                    options.frames = args
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(120);
                }
                "--source" => options.source = args.next(),
                "--save-dir" => options.save_dir = args.next().map(PathBuf::from),
                "--help" | "-h" => {
                    println!(
                        "pose_probe [--frames N] [--source camera|fault:no-camera|video:<path>] [--save-dir DIR]"
                    );
                    std::process::exit(0);
                }
                other => eprintln!("ignoring unknown argument {other}"),
            }
        }
        options
    }
}

fn mean(values: &[Duration]) -> Duration {
    if values.is_empty() {
        return Duration::ZERO;
    }
    let total: Duration = values.iter().sum();
    total / values.len() as u32
}

fn percentile(values: &[Duration], percentile: f32) -> Duration {
    if values.is_empty() {
        return Duration::ZERO;
    }
    let mut sorted = values.to_vec();
    sorted.sort();
    let index = ((sorted.len() - 1) as f32 * percentile).round() as usize;
    sorted[index]
}

fn save_annotated(
    directory: &std::path::Path,
    index: usize,
    frame: &raiden_pose::camera::VideoFrame,
    pose: &Pose,
) {
    let mut image =
        RgbImage::from_raw(frame.width, frame.height, frame.rgb.clone()).expect("frame dimensions");
    draw_skeleton(&mut image, pose);
    let path = directory.join(format!("pose_{index:04}.jpg"));
    image.save(&path).expect("save annotated frame");
    println!("saved {}", path.display());
}

fn draw_skeleton(image: &mut RgbImage, pose: &Pose) {
    let width = image.width() as f32;
    let height = image.height() as f32;
    let pixel = |keypoint: Keypoint| {
        (
            (keypoint.x * width).round().clamp(0.0, width - 1.0) as i32,
            (keypoint.y * height).round().clamp(0.0, height - 1.0) as i32,
        )
    };
    let required = [
        KeypointKind::LeftShoulder,
        KeypointKind::RightShoulder,
        KeypointKind::RightHip,
        KeypointKind::LeftHip,
        KeypointKind::LeftShoulder,
        KeypointKind::LeftHip,
        KeypointKind::LeftKnee,
        KeypointKind::LeftAnkle,
        KeypointKind::RightHip,
        KeypointKind::RightKnee,
        KeypointKind::RightAnkle,
        KeypointKind::LeftShoulder,
        KeypointKind::RightShoulder,
    ];
    for pair in required.windows(2) {
        let (x0, y0) = pixel(pose.get(pair[0]));
        let (x1, y1) = pixel(pose.get(pair[1]));
        draw_line(image, x0, y0, x1, y1, Rgb([40, 220, 140]));
    }
    for kind in KeypointKind::ALL {
        let keypoint = pose.get(kind);
        if keypoint.confidence < 0.10 {
            continue;
        }
        let (x, y) = pixel(keypoint);
        let color = if KeypointKind::REQUIRED.contains(&kind) {
            Rgb([40, 220, 140])
        } else {
            Rgb([250, 210, 90])
        };
        draw_dot(image, x, y, 5, color);
    }
}

fn draw_line(image: &mut RgbImage, x0: i32, y0: i32, x1: i32, y1: i32, color: Rgb<u8>) {
    let steps = (x1 - x0).abs().max((y1 - y0).abs()).max(1);
    for step in 0..=steps {
        let x = x0 + (x1 - x0) * step / steps;
        let y = y0 + (y1 - y0) * step / steps;
        draw_dot(image, x, y, 2, color);
    }
}

fn draw_dot(image: &mut RgbImage, x: i32, y: i32, radius: i32, color: Rgb<u8>) {
    for dy in -radius..=radius {
        for dx in -radius..=radius {
            if dx * dx + dy * dy > radius * radius {
                continue;
            }
            let px = x + dx;
            let py = y + dy;
            if px >= 0 && py >= 0 && (px as u32) < image.width() && (py as u32) < image.height() {
                image.put_pixel(px as u32, py as u32, color);
            }
        }
    }
}
