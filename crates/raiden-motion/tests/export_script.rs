//! End-to-end self-tests for `tools/motion-export/` using pure-synthetic inputs.
//!
//! The Python converter is invoked through the real `raiden-motion-cli` for
//! keypoint mode and standalone for SMPL mode; every produced `.rmotion` is
//! parsed strictly by `raiden-motion` and checked for loop seam and finiteness.

use std::path::{Path, PathBuf};
use std::process::Command;

use raiden_avatar::CORE_BONES;
use raiden_motion::clip::MotionClip;
use raiden_motion::geometry::{absolute_rotations, rotation_angle_between};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repo root")
}

fn python() -> String {
    if let Ok(explicit) = std::env::var("RAIDEN_PYTHON")
        && !explicit.trim().is_empty()
    {
        return explicit;
    }
    for candidate in ["python3", "python"] {
        if let Ok(output) = Command::new(candidate).arg("--version").output()
            && output.status.success()
            && String::from_utf8_lossy(&output.stdout)
                .to_lowercase()
                .contains("python")
        {
            return candidate.to_string();
        }
    }
    if let Ok(output) = Command::new("uv").args(["python", "find"]).output()
        && output.status.success()
    {
        let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if !path.is_empty() && Path::new(&path).is_file() {
            return path;
        }
    }
    panic!("需要 Python 3 运行 tools/motion-export 自测（可用 RAIDEN_PYTHON 指定解释器）");
}

fn converter() -> PathBuf {
    repo_root()
        .join("tools/motion-export/rmotion_convert.py")
        .canonicalize()
        .expect("converter script")
}

fn run_python(python: &str, args: &[&str], current_dir: &Path) -> std::process::Output {
    let output = Command::new(python)
        .args(args)
        .current_dir(current_dir)
        .env("RAIDEN_MOTION_CLI", env!("CARGO_BIN_EXE_raiden-motion-cli"))
        .env("PYTHONUTF8", "1")
        .env("PYTHONIOENCODING", "utf-8")
        .output()
        .unwrap_or_else(|error| panic!("无法启动 Python：{error}"));
    if !output.status.success() {
        panic!(
            "Python 命令失败：{args:?}\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
    }
    output
}

fn loop_seam_degrees(clip: &MotionClip) -> f32 {
    let first = clip.keyframes.first().expect("first keyframe");
    let last = clip.keyframes.last().expect("last keyframe");
    let first_abs = absolute_rotations(&first.rotations);
    let last_abs = absolute_rotations(&last.rotations);
    let mut maximum = 0.0_f32;
    for (index, _role) in CORE_BONES.into_iter().enumerate() {
        maximum = maximum.max(rotation_angle_between(first_abs[index], last_abs[index]));
    }
    maximum.to_degrees()
}

fn assert_strict_clip(path: &Path, expected_frames: Option<usize>) {
    let clip = MotionClip::read_file(path).unwrap_or_else(|error| {
        panic!("{} 未通过 raiden-motion 严格解析：{error}", path.display())
    });
    clip.validate().expect("strict validation");
    assert!(clip.schema_version == 1);
    assert!(clip.keyframes.len() >= 2);
    if let Some(expected) = expected_frames {
        assert_eq!(clip.keyframes.len(), expected, "{}", path.display());
    }
    for (frame_index, keyframe) in clip.keyframes.iter().enumerate() {
        assert!(keyframe.hip_drop.is_finite());
        assert!(keyframe.root_xz.iter().all(|value| value.is_finite()));
        for rotation in keyframe.rotations {
            assert!(rotation.is_finite());
            assert!((rotation.length_squared() - 1.0).abs() < 1e-3);
        }
        keyframe
            .validate(frame_index)
            .expect("keyframe finite validation");
    }
    let seam = loop_seam_degrees(&clip);
    assert!(
        seam < 3.0,
        "{} 循环接缝 {seam:.3}° 应小于 3°",
        path.display()
    );
    let template = clip
        .kinematic_template
        .as_ref()
        .unwrap_or_else(|| panic!("{} 缺少 kinematic_template", path.display()));
    assert!(
        !template.drivers.is_empty(),
        "{} 缺少驱动关节",
        path.display()
    );
    template.validate().expect("template validation");
    assert_eq!(
        clip.metadata.get("synthetic").map(String::as_str),
        Some("true"),
        "synthetic marker must be preserved in metadata"
    );
}

#[test]
fn python_unittest_suite_passes_with_rust_cli() {
    let python = python();
    let tests_dir = repo_root().join("tools/motion-export/tests");
    let tests_arg = tests_dir.to_string_lossy().into_owned();
    let output = run_python(
        &python,
        &["-m", "unittest", "discover", "-s", tests_arg.as_str(), "-v"],
        &repo_root(),
    );
    println!("{}", String::from_utf8_lossy(&output.stderr));
}

#[test]
fn generated_clips_parse_strictly_and_have_sub_three_degree_seam() {
    let python = python();
    let script = converter();
    let directory = tempfile::tempdir().expect("temp dir");
    let synthetic = repo_root().join("tools/motion-export/tests/synthetic.py");
    let fixtures = directory.path().join("inputs");
    let fixtures_arg = fixtures.to_string_lossy().into_owned();
    let synthetic_arg = synthetic.to_string_lossy().into_owned();
    run_python(
        &python,
        &[synthetic_arg.as_str(), "--out-dir", fixtures_arg.as_str()],
        &repo_root(),
    );

    let script_arg = script.to_string_lossy().into_owned();
    let cases = [
        ("keypoints", "coco17.json", "coco17.rmotion", None),
        ("keypoints", "h36m17.json", "h36m17.rmotion", None),
        ("smpl", "smpl_local.json", "smpl_local.rmotion", Some(91)),
        ("smpl", "smpl_global.json", "smpl_global.rmotion", Some(91)),
        ("smpl", "smpl_gvhmer.json", "smpl_gvhmer.rmotion", Some(91)),
    ];
    for (mode, input_name, output_name, expected_frames) in cases {
        let input = fixtures.join(input_name);
        let output_path = directory.path().join(output_name);
        let input_arg = input.to_string_lossy().into_owned();
        let output_arg = output_path.to_string_lossy().into_owned();
        run_python(
            &python,
            &[
                script_arg.as_str(),
                mode,
                "--input",
                input_arg.as_str(),
                "--output",
                output_arg.as_str(),
            ],
            &repo_root(),
        );
        assert_strict_clip(&output_path, expected_frames);

        let validate = Command::new(env!("CARGO_BIN_EXE_raiden-motion-cli"))
            .args([
                "validate",
                "--input",
                output_arg.as_str(),
                "--max-seam-deg",
                "3.0",
            ])
            .output()
            .expect("cli validate");
        assert!(
            validate.status.success(),
            "validate failed for {output_name}: {}",
            String::from_utf8_lossy(&validate.stderr)
        );
    }
}
