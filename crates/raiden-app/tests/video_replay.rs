//! End-to-end benchmark replay: local frames -> bundled ONNX model ->
//! timestamped COCO-17 keypoints -> station self-check unlock.
//!
//! No camera, network or display is required. The fixture is a public-domain
//! full-length portrait from the Library of Congress, recorded as a 90-frame
//! 30 FPS manifest so timestamps are deterministic. This is the downstream
//! automated acceptance path for issue #9.

#![cfg(windows)]

use std::time::Duration;

use raiden_app::pose::engine::PoseEngine;
use raiden_pose::camera::{CameraSource, VideoFileCameraSource};
use raiden_pose::keypoint::KeypointKind;
use raiden_pose::station::StationCheck;

#[test]
fn benchmark_video_produces_stable_timestamped_keypoints_and_unlocks() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let model = raiden_app::pose::engine::default_model_path().expect("bundled model");
    let manifest = root.join("benchmarks/videos/person-front.frames.json");
    let mut source = VideoFileCameraSource::open(&manifest).expect("open benchmark manifest");
    let mut engine = PoseEngine::load(&model).expect("load pose model");
    let mut station = StationCheck::default();
    station.reset();

    let mut expected_timestamp = Duration::ZERO;
    let mut unlock_at = None;
    let mut visible_full_body = 0;
    let mut first_shoulder = None;

    for index in 0..90 {
        let frame = source.next_frame().expect("benchmark frame");
        assert_eq!(
            frame.timestamp, expected_timestamp,
            "file timestamps must not depend on inference speed"
        );
        expected_timestamp += Duration::from_millis(33);

        let pose = engine
            .estimate(&frame.rgb, frame.width, frame.height)
            .expect("inference");
        let pose = raiden_app::pose::engine::has_required_body(&pose, 0.10).then_some(pose);
        let snapshot = station.update(frame.timestamp, pose.as_ref());
        if snapshot.visible_required == 8 {
            visible_full_body += 1;
        }
        if snapshot.is_ready() && unlock_at.is_none() {
            unlock_at = Some((index, frame.timestamp));
        }

        if let Some(pose) = pose {
            let shoulder = pose.get(KeypointKind::LeftShoulder);
            if let Some(reference) = first_shoulder {
                let reference: raiden_pose::Keypoint = reference;
                assert!(
                    (shoulder.x - reference.x).abs() < 0.02
                        && (shoulder.y - reference.y).abs() < 0.02,
                    "identical frames must produce stable keypoints"
                );
            } else {
                first_shoulder = Some(shoulder);
            }
        }
    }

    assert!(
        visible_full_body >= 60,
        "expected a stable full body, got {visible_full_body}/90"
    );
    let (index, timestamp) = unlock_at.expect("station should unlock from the benchmark");
    assert!(
        timestamp >= Duration::from_millis(1_500),
        "unlocked too early at {timestamp:?}"
    );
    assert!(index >= 45, "1.5 s at 30 FPS needs at least 46 frames");
    assert_eq!(
        source.next_frame(),
        Err(raiden_pose::CameraError::EndOfStream)
    );
}
