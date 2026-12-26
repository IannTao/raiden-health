//! Lightweight command-line front end for the `raiden-motion` pipeline.
//!
//! `tools/motion-export/` uses this binary so external keypoint exports go
//! through the exact same filter → segment → solve → loop-blend → template
//! pipeline as the app, with zero duplicated math.

use std::collections::BTreeMap;
use std::fs;
use std::process::ExitCode;

use glam::Vec3;
use raiden_avatar::CORE_BONES;
use raiden_motion::clip::MotionClip;
use raiden_motion::geometry::{absolute_rotations, rotation_angle_between};
use raiden_motion::pose3d::{KEYPOINT_COUNT, Pose3dFrame, Pose3dSequence};
use raiden_motion::segment::CycleSelection;
use raiden_motion::{CropRange, MotionOptions, build_motion_clip};
use serde_json::Value;

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(command) = args.first().map(String::as_str) else {
        return Err(usage());
    };
    match command {
        "solve" => solve_command(&args[1..]),
        "validate" => validate_command(&args[1..]),
        "-h" | "--help" | "help" => {
            println!("{}", usage());
            Ok(())
        }
        other => Err(format!("{other} 不是支持的命令。\n{}", usage())),
    }
}

fn usage() -> String {
    [
        "用法：",
        "  raiden-motion-cli solve --input <关节点输入.json> --output <动作.rmotion>",
        "  raiden-motion-cli validate --input <动作.rmotion> [--max-seam-deg <上限>]",
    ]
    .join("\n")
}

fn option_value(args: &[String], name: &str) -> Result<Option<String>, String> {
    let mut index = 0;
    let mut found = None;
    while index < args.len() {
        if args[index] == name {
            let Some(value) = args.get(index + 1) else {
                return Err(format!("参数 {name} 缺少取值。"));
            };
            found = Some(value.clone());
            index += 2;
        } else {
            index += 1;
        }
    }
    Ok(found)
}

fn required_option(args: &[String], name: &str) -> Result<String, String> {
    option_value(args, name)?.ok_or_else(|| format!("缺少必需参数 {name}。"))
}

fn solve_command(args: &[String]) -> Result<(), String> {
    let input = required_option(args, "--input")?;
    let output = required_option(args, "--output")?;
    let text =
        fs::read_to_string(&input).map_err(|error| format!("无法读取关节点输入文件：{error}"))?;
    let value: Value =
        serde_json::from_str(&text).map_err(|error| format!("无法解析关节点输入 JSON：{error}"))?;
    let (sequence, options) = parse_normalized_input(&value)?;
    let result = build_motion_clip(&sequence, &options).map_err(|error| error.to_string())?;
    result
        .clip
        .write_file(&output)
        .map_err(|error| error.to_string())?;
    let summary = serde_json::json!({
        "schema_version": result.clip.schema_version,
        "fps": result.clip.fps,
        "cycle_seconds": result.clip.cycle_seconds,
        "keyframes": result.clip.keyframes.len(),
        "drivers": result.template.drivers.len(),
        "primary_joint": result
            .clip
            .metadata
            .get("primary_joint")
            .cloned()
            .unwrap_or_default(),
        "output": output,
    });
    println!("{summary}");
    Ok(())
}

fn validate_command(args: &[String]) -> Result<(), String> {
    let input = required_option(args, "--input")?;
    let max_seam = option_value(args, "--max-seam-deg")?
        .map(|text| {
            text.parse::<f64>()
                .map_err(|_| format!("--max-seam-deg={text} 不是有效数值。"))
        })
        .transpose()?;
    let clip = MotionClip::read_file(&input).map_err(|error| error.to_string())?;
    let seam_deg = loop_seam_degrees(&clip);
    if let Some(limit) = max_seam
        && seam_deg > limit
    {
        return Err(format!("循环接缝 {seam_deg:.3}° 超过上限 {limit:.3}°。"));
    }
    let finite = clip.keyframes.iter().all(|frame| {
        frame.hip_drop.is_finite() && frame.root_xz.iter().all(|value| value.is_finite())
    });
    let summary = serde_json::json!({
        "schema_version": clip.schema_version,
        "fps": clip.fps,
        "cycle_seconds": clip.cycle_seconds,
        "keyframes": clip.keyframes.len(),
        "finite": finite,
        "seam_deg": seam_deg,
        "has_template": clip.kinematic_template.is_some(),
        "drivers": clip
            .kinematic_template
            .as_ref()
            .map_or(0, |template| template.drivers.len()),
    });
    println!("{summary}");
    Ok(())
}

fn loop_seam_degrees(clip: &MotionClip) -> f64 {
    let (Some(first), Some(last)) = (clip.keyframes.first(), clip.keyframes.last()) else {
        return 0.0;
    };
    let first_abs = absolute_rotations(&first.rotations);
    let last_abs = absolute_rotations(&last.rotations);
    let mut maximum = 0.0_f64;
    for (index, role) in CORE_BONES.into_iter().enumerate() {
        let _ = role;
        let angle = f64::from(rotation_angle_between(first_abs[index], last_abs[index]));
        if angle > maximum {
            maximum = angle;
        }
    }
    maximum.to_degrees()
}

fn parse_f32(value: &Value, field: &str) -> Result<f32, String> {
    let number = value
        .as_f64()
        .ok_or_else(|| format!("字段 {field} 必须是数值。"))?;
    let parsed = number as f32;
    if !number.is_finite() || !parsed.is_finite() {
        return Err(format!("字段 {field} 必须是有限数值。"));
    }
    Ok(parsed)
}

fn parse_f64(value: &Value, field: &str) -> Result<f64, String> {
    let number = value
        .as_f64()
        .ok_or_else(|| format!("字段 {field} 必须是数值。"))?;
    if !number.is_finite() {
        return Err(format!("字段 {field} 必须是有限数值。"));
    }
    Ok(number)
}

fn parse_vec3(value: &Value, context: &str) -> Result<Vec3, String> {
    let array = value
        .as_array()
        .ok_or_else(|| format!("{context} 必须是 [x, y, z] 数组。"))?;
    if array.len() < 3 {
        return Err(format!("{context} 至少需要 3 个坐标。"));
    }
    Ok(Vec3::new(
        parse_f32(&array[0], context)?,
        parse_f32(&array[1], context)?,
        parse_f32(&array[2], context)?,
    ))
}

fn parse_layout(value: &Value) -> Result<&'static str, String> {
    let name = value
        .get("layout")
        .or_else(|| value.get("format"))
        .and_then(Value::as_str)
        .unwrap_or("coco17")
        .trim()
        .to_ascii_lowercase();
    match name.replace(['_', '-'], "").as_str() {
        "coco17" | "coco" | "wholebody" => Ok("coco17"),
        "h36m17" | "h36m" | "human36m" => Ok("h36m17"),
        other => Err(format!(
            "不支持的关节点布局 {other}（仅支持 coco17 与 h36m17）。"
        )),
    }
}

fn parse_sequence(value: &Value) -> Result<Pose3dSequence, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "关节点输入顶层必须是 JSON 对象。".to_string())?;
    let fps = parse_f32(
        object
            .get("fps")
            .ok_or_else(|| "关节点输入缺少 fps。".to_string())?,
        "fps",
    )?;
    if fps <= 0.0 || fps > 1000.0 {
        return Err(format!("关节点输入 fps={fps} 无效（需为 0–1000 的正数）。"));
    }
    let layout = parse_layout(value)?;
    let frames_value = object
        .get("frames")
        .or_else(|| object.get("poses"))
        .and_then(Value::as_array)
        .ok_or_else(|| "关节点输入缺少 frames 数组。".to_string())?;
    if frames_value.is_empty() {
        return Err("关节点输入没有任何帧。".to_string());
    }
    let mut frames = Vec::with_capacity(frames_value.len());
    for (frame_index, frame_value) in frames_value.iter().enumerate() {
        let frame = frame_value
            .as_object()
            .ok_or_else(|| format!("第 {frame_index} 帧必须是对象。"))?;
        let timestamp = match frame.get("timestamp") {
            Some(value) => parse_f64(value, &format!("第 {frame_index} 帧 timestamp"))?,
            None => frame_index as f64 / f64::from(fps),
        };
        let points_value = frame
            .get("positions")
            .or_else(|| frame.get("keypoints"))
            .or_else(|| frame.get("points"))
            .and_then(Value::as_array)
            .ok_or_else(|| format!("第 {frame_index} 帧缺少 positions 数组。"))?;
        if points_value.len() < KEYPOINT_COUNT {
            return Err(format!(
                "第 {frame_index} 帧关节点数量为 {}，至少需要 {KEYPOINT_COUNT} 个。",
                points_value.len()
            ));
        }
        let mut positions = [Vec3::ZERO; KEYPOINT_COUNT];
        let mut confidences = [1.0_f32; KEYPOINT_COUNT];
        let scores_value = frame
            .get("confidences")
            .or_else(|| frame.get("scores"))
            .and_then(Value::as_array);
        for joint in 0..KEYPOINT_COUNT {
            positions[joint] = parse_vec3(
                &points_value[joint],
                &format!("第 {frame_index} 帧第 {joint} 个点"),
            )?;
            if let Some(scores) = scores_value
                && let Some(score) = scores.get(joint)
                && !score.is_null()
            {
                confidences[joint] = parse_f32(
                    score,
                    &format!("第 {frame_index} 帧第 {joint} 个点的置信度"),
                )?;
            }
        }
        let toes = match frame.get("toes").and_then(Value::as_array) {
            Some(toes) if toes.len() >= 2 => {
                let left = parse_vec3(&toes[0], &format!("第 {frame_index} 帧左脚趾"))?;
                let right = parse_vec3(&toes[1], &format!("第 {frame_index} 帧右脚趾"))?;
                Some((left, right))
            }
            _ => None,
        };
        let mut parsed = if layout == "h36m17" {
            Pose3dFrame::from_h36m17(timestamp, positions, confidences)
        } else {
            Pose3dFrame::from_coco17(timestamp, positions, confidences)
        };
        if let Some((left, right)) = toes {
            parsed = parsed.with_toes(left, right);
        }
        frames.push(parsed);
    }
    let normalized_sequence =
        Pose3dSequence::new(fps, frames).map_err(|error| error.to_string())?;
    Ok(normalized_sequence)
}

fn parse_metadata(value: Option<&Value>) -> Result<BTreeMap<String, String>, String> {
    let mut metadata = BTreeMap::new();
    let Some(value) = value else {
        return Ok(metadata);
    };
    let object = value
        .as_object()
        .ok_or_else(|| "metadata 必须是字符串键值对象。".to_string())?;
    for (key, entry) in object {
        let text = entry
            .as_str()
            .ok_or_else(|| format!("metadata.{key} 必须是字符串。"))?;
        metadata.insert(key.clone(), text.to_string());
    }
    Ok(metadata)
}

fn parse_crop(value: &Value) -> Result<CropRange, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "options.crop 必须是对象。".to_string())?;
    if let (Some(start), Some(end)) = (object.get("start_frame"), object.get("end_frame")) {
        let start_frame = start
            .as_u64()
            .ok_or_else(|| "options.crop.start_frame 必须是非负整数。".to_string())?
            as usize;
        let end_frame = end
            .as_u64()
            .ok_or_else(|| "options.crop.end_frame 必须是非负整数。".to_string())?
            as usize;
        return Ok(CropRange::Frames {
            start_frame,
            end_frame,
        });
    }
    if let (Some(start), Some(end)) = (object.get("start_sec"), object.get("end_sec")) {
        return Ok(CropRange::Seconds {
            start_sec: parse_f32(start, "options.crop.start_sec")?,
            end_sec: parse_f32(end, "options.crop.end_sec")?,
        });
    }
    Err("options.crop 需要 start_frame/end_frame 或 start_sec/end_sec。".to_string())
}

fn parse_cycle(value: &Value) -> Result<CycleSelection, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "options.cycle 必须是对象。".to_string())?;
    if object.get("mode").and_then(Value::as_str) == Some("auto") {
        return Ok(CycleSelection::Auto);
    }
    let start_frame = object
        .get("start_frame")
        .and_then(Value::as_u64)
        .ok_or_else(|| "options.cycle.start_frame 必须是非负整数。".to_string())?
        as usize;
    let end_frame = object
        .get("end_frame")
        .and_then(Value::as_u64)
        .ok_or_else(|| "options.cycle.end_frame 必须是非负整数。".to_string())?
        as usize;
    Ok(CycleSelection::Explicit {
        start_frame,
        end_frame,
    })
}

fn parse_normalized_input(value: &Value) -> Result<(Pose3dSequence, MotionOptions), String> {
    let sequence = parse_sequence(value)?;
    let mut options = MotionOptions::default();
    let Some(object) = value.as_object() else {
        return Err("关节点输入顶层必须是 JSON 对象。".to_string());
    };
    if let Some(options_value) = object.get("options").and_then(Value::as_object) {
        if let Some(crop) = options_value.get("crop") {
            options.crop = Some(parse_crop(crop)?);
        }
        if let Some(cycle) = options_value.get("cycle") {
            options.cycle = parse_cycle(cycle)?;
        }
        if let Some(metadata) = options_value.get("metadata") {
            options.metadata = parse_metadata(Some(metadata))?;
        }
        if let Some(solver) = options_value.get("solver").and_then(Value::as_object) {
            if let Some(value) = solver.get("foot_grounding").and_then(Value::as_bool) {
                options.solver.foot_grounding = value;
            }
            if let Some(value) = solver.get("max_elbow_bend_rad") {
                options.solver.max_elbow_bend_rad =
                    parse_f32(value, "options.solver.max_elbow_bend_rad")?;
            }
            if let Some(value) = solver.get("max_knee_bend_rad") {
                options.solver.max_knee_bend_rad =
                    parse_f32(value, "options.solver.max_knee_bend_rad")?;
            }
        }
        if let Some(segmentation) = options_value.get("segmentation").and_then(Value::as_object)
            && let Some(value) = segmentation.get("blend_fraction")
        {
            options.segmentation.blend_fraction =
                parse_f32(value, "options.segmentation.blend_fraction")?;
        }
    }
    if let Some(metadata) = object.get("metadata") {
        let parsed = parse_metadata(Some(metadata))?;
        for (key, value) in parsed {
            options.metadata.entry(key).or_insert(value);
        }
    }
    Ok((sequence, options))
}
