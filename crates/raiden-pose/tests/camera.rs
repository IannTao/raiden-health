use std::io::Write;
use std::time::Duration;

use raiden_pose::camera::{CameraError, CameraSource, FaultyCameraSource, VideoFileCameraSource};
use raiden_pose::simcc::{decode_simcc, unletterbox};
use raiden_pose::{KeypointKind, SIMCC_SPLIT_RATIO};

fn write_png(path: &std::path::Path, color: [u8; 3]) {
    let image = image::RgbImage::from_pixel(4, 4, image::Rgb(color));
    image.save(path).expect("write png");
}

#[test]
fn video_file_source_replays_timestamps_even_when_calls_are_immediate() {
    let directory = tempfile::tempdir().expect("temp dir");
    write_png(&directory.path().join("frame_000.png"), [255, 0, 0]);
    write_png(&directory.path().join("frame_001.png"), [0, 255, 0]);
    std::fs::write(directory.path().join("fps.txt"), "10").expect("fps");

    let mut source = VideoFileCameraSource::open(directory.path()).expect("open");
    let first = source.next_frame().expect("first");
    let second = source.next_frame().expect("second");
    assert_eq!(first.timestamp, Duration::ZERO);
    assert_eq!(second.timestamp, Duration::from_millis(100));
    assert_eq!(first.width, 4);
    assert_eq!(first.height, 4);
    assert_eq!(&first.rgb[0..3], &[255, 0, 0]);
    assert_eq!(&second.rgb[0..3], &[0, 255, 0]);
    assert_eq!(source.next_frame(), Err(CameraError::EndOfStream));
}

#[test]
fn video_manifest_uses_explicit_timestamps_and_loops_when_asked() {
    let directory = tempfile::tempdir().expect("temp dir");
    write_png(&directory.path().join("a.png"), [10, 20, 30]);
    write_png(&directory.path().join("b.png"), [40, 50, 60]);
    let manifest = r#"{
        "frames": [
            {"path": "a.png", "timestamp_ms": 0},
            {"path": "b.png", "timestamp_ms": 33}
        ]
    }"#;
    std::fs::write(directory.path().join("frames.json"), manifest).expect("manifest");

    let mut source =
        VideoFileCameraSource::open(directory.path().join("frames.json")).expect("open manifest");
    assert_eq!(source.next_frame().expect("a").timestamp, Duration::ZERO);
    assert_eq!(
        source.next_frame().expect("b").timestamp,
        Duration::from_millis(33)
    );
    assert_eq!(source.next_frame(), Err(CameraError::EndOfStream));

    let mut looping =
        VideoFileCameraSource::open_realtime(directory.path().join("frames.json"), true)
            .expect("open loop");
    let timestamps = (0..3)
        .map(|_| looping.next_frame().expect("frame").timestamp)
        .collect::<Vec<_>>();
    assert_eq!(timestamps[0], Duration::ZERO);
    assert_eq!(timestamps[1], Duration::from_millis(33));
    assert!(
        timestamps[2] > timestamps[1],
        "looped timestamps must stay monotonic: {timestamps:?}"
    );
}

#[test]
fn y4m_source_decodes_rgb_and_reports_file_timestamps() {
    let directory = tempfile::tempdir().expect("temp dir");
    let path = directory.path().join("clip.y4m");
    let mut file = std::fs::File::create(&path).expect("create y4m");
    writeln!(file, "YUV4MPEG2 W4 H4 F25:1 Ip A1:1 C420jpeg").expect("header");
    for frame in 0..2 {
        writeln!(file, "FRAME").expect("frame header");
        // 4x4 luma + 2x2 U + 2x2 V.
        file.write_all(&[16 + frame as u8 * 20; 16]).expect("y");
        file.write_all(&[128; 4]).expect("u");
        file.write_all(&[128; 4]).expect("v");
    }
    file.flush().expect("flush");

    let mut source = VideoFileCameraSource::open(&path).expect("open y4m");
    let first = source.next_frame().expect("first");
    let second = source.next_frame().expect("second");
    assert_eq!(first.timestamp, Duration::ZERO);
    assert_eq!(second.timestamp, Duration::from_millis(40));
    assert_eq!(first.width, 4);
    assert_eq!(first.rgb.len(), 4 * 4 * 3);
    assert!(first.rgb[1] < second.rgb[1]);
    assert_eq!(source.next_frame(), Err(CameraError::EndOfStream));
}

#[test]
fn faulty_sources_report_actionable_reasons_and_never_panic() {
    let mut no_camera = FaultyCameraSource::no_camera();
    let error = no_camera.next_frame().expect_err("fault");
    assert_eq!(error, CameraError::NoCamera);
    assert!(error.message_zh().contains("未检测到摄像头"));
    assert!(error.guidance_zh().contains("设备管理器"));
    assert!(error.blocks_station_check());

    let mut denied = FaultyCameraSource::permission_denied();
    let error = denied.next_frame().expect_err("fault");
    assert!(error.message_zh().contains("权限"));
    assert!(error.guidance_zh().contains("隐私和安全性"));
    assert!(error.guidance_zh().contains("桌面应用"));
}

#[test]
fn simcc_decoding_maps_bin_peaks_to_normalised_coordinates() {
    let count = 17;
    let bins_x = 384;
    let bins_y = 512;
    let mut simcc_x = vec![0.0f32; count * bins_x];
    let mut simcc_y = vec![0.0f32; count * bins_y];
    // Put the left shoulder peak at input x=96, y=64.
    let shoulder = KeypointKind::LeftShoulder.coco_index();
    simcc_x[shoulder * bins_x + (96.0 * SIMCC_SPLIT_RATIO) as usize] = 0.8;
    simcc_y[shoulder * bins_y + (64.0 * SIMCC_SPLIT_RATIO) as usize] = 0.6;
    let pose = decode_simcc(&simcc_x, &simcc_y, 192.0, 256.0).expect("decode");
    let keypoint = pose.get(KeypointKind::LeftShoulder);
    assert!((keypoint.x - 0.5).abs() < 1e-4);
    assert!((keypoint.y - 0.25).abs() < 1e-4);
    assert!((keypoint.confidence - 0.7).abs() < 1e-4);
    assert!(pose.get(KeypointKind::Nose).confidence <= 0.0);
}

#[test]
fn simcc_decoding_rejects_malformed_output_without_panicking() {
    assert!(decode_simcc(&[], &[], 192.0, 256.0).is_err());
    assert!(decode_simcc(&[1.0; 10], &[1.0; 10], 192.0, 256.0).is_err());
}

#[test]
fn letterbox_mapping_restores_source_coordinates() {
    let mut pose = raiden_pose::station::synthetic_pose(0.0);
    pose.set(
        KeypointKind::LeftAnkle,
        raiden_pose::Keypoint::new(0.0, 0.0, 0.9),
    );
    let mapped = unletterbox(
        &pose,
        raiden_pose::simcc::SourceMapping::new(192.0, 256.0, 0.0, 0.0, 1.0, 192.0, 256.0),
    );
    let ankle = mapped.get(KeypointKind::LeftAnkle);
    assert!(ankle.x.abs() < 1e-4);
    assert!(ankle.y.abs() < 1e-4);
}
