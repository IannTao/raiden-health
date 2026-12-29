//! Developer acceptance tool for #98: probe a local video with Windows Media
//! Foundation and/or run the complete offline `.rmotion` extraction pipeline.
//!
//! Usage:
//!   cargo run -p raiden-motion-extract --example extract_video -- \
//!     --video <path> --start 0 --end 10 --output <file>.rmotion \
//!     --model-dir <dir-with-rtmw3d-x.onnx> [--fps 30]
//!   cargo run -p raiden-motion-extract --example extract_video -- \
//!     --video <path> --probe --start 10 --end 10.5 [--fps 30]
//!   ... --cancel-after-frames 1 [--hold-ms 3000]

use std::path::PathBuf;
use std::time::Instant;

use glam::Vec3;
use raiden_motion::collection::format_time_range;
use raiden_motion_extract::{
    CancellationToken, ExtractSpec, ExtractionEvent, ExtractionMode, ExtractionRequest,
    ExtractionTask, RawVideoReader, Resampler, VideoMetadata,
};

fn final_clip_checks(clip: &raiden_motion::clip::MotionClip) -> (usize, usize, usize) {
    let mut non_finite = 0usize;
    let mut reverse_elbows = 0usize;
    let mut reverse_knees = 0usize;
    for keyframe in &clip.keyframes {
        if !keyframe.hip_drop.is_finite() || keyframe.root_xz.iter().any(|value| !value.is_finite())
        {
            non_finite += 1;
        }
        for rotation in keyframe.rotations {
            if !rotation.is_finite() || (rotation.length_squared() - 1.0).abs() > 1e-3 {
                non_finite += 1;
            }
        }
        for index in [6usize, 9usize] {
            let direction = keyframe.rotations[index] * Vec3::NEG_Y;
            // Allow tiny slerp/quantisation tolerance (< ~0.6°) after loop blend.
            if direction.z < -0.01 {
                reverse_elbows += 1;
            }
        }
        for index in [12usize, 15usize] {
            let direction = keyframe.rotations[index] * Vec3::NEG_Y;
            if direction.z > 0.01 {
                reverse_knees += 1;
            }
        }
    }
    (non_finite, reverse_elbows, reverse_knees)
}

struct Args {
    video: PathBuf,
    start: f32,
    end: f32,
    fps: f32,
    output: Option<PathBuf>,
    model_dir: Option<PathBuf>,
    probe: bool,
    cancel_after_frames: Option<usize>,
    hold_ms: u64,
    collection: bool,
    output_dir: Option<PathBuf>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let mut video = None;
    let mut start = 0.0_f32;
    let mut end = None;
    let mut fps = 30.0_f32;
    let mut output = None;
    let mut model_dir = None;
    let mut probe = false;
    let mut cancel_after_frames = None;
    let mut hold_ms = 0_u64;
    let mut collection = false;
    let mut output_dir = None;
    while let Some(arg) = args.next() {
        let value = |args: &mut std::iter::Skip<std::env::Args>, name: &str| {
            args.next()
                .ok_or_else(|| format!("missing value for {name}"))
        };
        match arg.as_str() {
            "--video" => video = Some(PathBuf::from(value(&mut args, "--video")?)),
            "--start" => {
                start = value(&mut args, "--start")?
                    .parse()
                    .map_err(|_| "bad start")?
            }
            "--end" => end = Some(value(&mut args, "--end")?.parse().map_err(|_| "bad end")?),
            "--fps" => fps = value(&mut args, "--fps")?.parse().map_err(|_| "bad fps")?,
            "--output" => output = Some(PathBuf::from(value(&mut args, "--output")?)),
            "--model-dir" => model_dir = Some(PathBuf::from(value(&mut args, "--model-dir")?)),
            "--probe" => probe = true,
            "--cancel-after-frames" => {
                cancel_after_frames = Some(
                    value(&mut args, "--cancel-after-frames")?
                        .parse()
                        .map_err(|_| "bad cancel-after-frames")?,
                )
            }
            "--hold-ms" => {
                hold_ms = value(&mut args, "--hold-ms")?
                    .parse()
                    .map_err(|_| "bad hold-ms")?
            }
            "--collection" => collection = true,
            "--output-dir" => output_dir = Some(PathBuf::from(value(&mut args, "--output-dir")?)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    let video = video.ok_or_else(|| "missing --video".to_string())?;
    let end = end.unwrap_or(f32::INFINITY);
    Ok(Args {
        video,
        start,
        end,
        fps,
        output,
        model_dir,
        probe,
        cancel_after_frames,
        hold_ms,
        collection,
        output_dir,
    })
}

fn probe_video(args: &Args) -> Result<(), String> {
    let reader = raiden_motion_extract::wmf::WmfVideoReader::open(&args.video)
        .map_err(|error| format!("{} ({})", error.message_zh(), error.guidance_zh()))?;
    let metadata: VideoMetadata = reader.metadata();
    println!(
        "METADATA width={} height={} duration_sec={:.3} source_fps={:.3}",
        metadata.width, metadata.height, metadata.duration_sec, metadata.source_fps
    );
    let end = if args.end.is_finite() {
        args.end
    } else {
        metadata.duration_sec as f32
    };
    if args.start <= 0.0 && end >= metadata.duration_sec as f32 - 0.05 {
        return Ok(());
    }
    let spec = ExtractSpec {
        start_sec: f64::from(args.start),
        end_sec: f64::from(end),
        fps: f64::from(args.fps),
    };
    let resampler = Resampler::new(reader, spec)
        .map_err(|error| format!("{} ({})", error.message_zh(), error.guidance_zh()))?;
    let token = CancellationToken::new();
    let frames = resampler
        .collect_all(&token)
        .map_err(|error| format!("{} ({})", error.message_zh(), error.guidance_zh()))?;
    let first = frames
        .first()
        .map(|frame| frame.timestamp_sec)
        .unwrap_or(0.0);
    let last = frames
        .last()
        .map(|frame| frame.timestamp_sec)
        .unwrap_or(0.0);
    println!(
        "SLICE start={:.3} end={:.3} fps={:.3} frames={} first_ts={:.4} last_ts={:.4} size={}x{}",
        args.start,
        end,
        args.fps,
        frames.len(),
        first,
        last,
        metadata.width,
        metadata.height
    );
    Ok(())
}

fn main() {
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("argument error: {message}");
            std::process::exit(2);
        }
    };
    if args.probe {
        if let Err(message) = probe_video(&args) {
            eprintln!("PROBE_FAILED: {message}");
            std::process::exit(1);
        }
        return;
    }
    let end = if args.end.is_finite() {
        args.end
    } else {
        eprintln!("--end is required for extraction");
        std::process::exit(2);
    };
    let mut request =
        ExtractionRequest::new(&args.video, args.start, end).with_target_fps(args.fps);
    if args.collection {
        request = request.with_mode(ExtractionMode::Collection);
    }
    if let Some(model_dir) = args.model_dir {
        request = request.with_model_dir(model_dir);
    }
    let start = Instant::now();
    let task = ExtractionTask::spawn(request);
    println!("PID {}", std::process::id());
    let mut cancelled = false;
    let mut cancel_requested_at: Option<Instant> = None;
    let terminal = loop {
        match task.recv() {
            Ok(ExtractionEvent::Progress(progress)) => {
                let eta = progress
                    .throughput
                    .eta_seconds
                    .map(|seconds| format!("{seconds:.2}s"))
                    .unwrap_or_else(|| "--".to_string());
                println!(
                    "PROGRESS stage={} overall={:.3} stage={:.3} frame={}/{} accel={} status={} fps={:.1} eta={} {}",
                    progress.stage.label_zh(),
                    progress.overall_fraction,
                    progress.stage_fraction,
                    progress.frame_index + 1,
                    progress.total_frames,
                    progress.acceleration.badge_zh(),
                    progress.acceleration.message_zh,
                    progress.throughput.fps,
                    eta,
                    progress.message
                );
                if let Some(limit) = args.cancel_after_frames
                    && !cancelled
                    && progress.frame_index + 1 >= limit
                    && progress.stage == raiden_motion_extract::ExtractionStage::PoseInference
                {
                    println!("CANCEL_REQUEST at frame {}", progress.frame_index + 1);
                    cancel_requested_at = Some(Instant::now());
                    task.cancel();
                    cancelled = true;
                }
            }
            Ok(event) if event.is_terminal() => break event,
            Ok(_) => {}
            Err(error) => {
                eprintln!("EVENT_CHANNEL_ERROR: {error}");
                break ExtractionEvent::Failed(
                    raiden_motion_extract::ExtractionError::WorkerPanicked(error.to_string()),
                );
            }
        }
    };
    task.join();
    let elapsed = start.elapsed();
    match terminal {
        ExtractionEvent::Completed(output) => {
            let validation = output.clip.validate();
            if let Err(error) = &validation {
                eprintln!("CLIP_INVALID: {error}");
                std::process::exit(1);
            }
            let stats = &output.stats;
            let (non_finite, reverse_elbows, reverse_knees) = final_clip_checks(&output.clip);
            println!(
                "FINAL_CHECK validate=ok nonfinite={} reverse_elbows={} reverse_knees={}",
                non_finite, reverse_elbows, reverse_knees
            );
            println!(
                "COMPLETED elapsed_ms={} accelerator={} status={} extracted_frames={} pose_frames={} missing_frames={} poses_with_toes={} avg_conf={:.4} avg_required_conf={:.4} primary_joint={} cycle_seconds={:.4} keyframes={} max_hip_drop={:.5} loop_seam_deg={:.5} clamped_elbows={} clamped_knees={} clamped_ankles={} filter_coverage={:.4} interpolated_samples={}",
                elapsed.as_millis(),
                stats.acceleration.badge_zh(),
                stats.acceleration.message_zh,
                stats.extracted_frames,
                stats.pose_frames,
                stats.missing_frames,
                stats.poses_with_toes,
                stats.average_confidence,
                stats.average_required_confidence,
                stats.primary_joint,
                stats.cycle_seconds,
                stats.keyframe_count,
                stats.max_hip_drop,
                stats.loop_seam_angle_degrees,
                stats.clamped_elbows,
                stats.clamped_knees,
                stats.clamped_ankles,
                stats.filter_coverage,
                stats.interpolated_samples
            );
            if let Some(output_path) = args.output {
                if let Err(error) = output.clip.write_file(&output_path) {
                    eprintln!("WRITE_FAILED: {error}");
                    std::process::exit(1);
                }
                println!("WROTE {}", output_path.display());
            }
        }
        ExtractionEvent::Cancelled => {
            let cancel_latency_ms = cancel_requested_at
                .map(|instant| instant.elapsed().as_millis())
                .unwrap_or(0);
            println!(
                "CANCELLED elapsed_ms={} cancel_latency_ms={}",
                elapsed.as_millis(),
                cancel_latency_ms
            );
            if args.hold_ms > 0 {
                println!("HOLDING_MS {}", args.hold_ms);
                std::thread::sleep(std::time::Duration::from_millis(args.hold_ms));
            }
        }
        ExtractionEvent::Failed(error) => {
            eprintln!(
                "FAILED code={} message={} guidance={}",
                error.code(),
                error.message_zh(),
                error.guidance_zh()
            );
            std::process::exit(1);
        }
        ExtractionEvent::CollectionCompleted(output) => {
            let stats = &output.stats;
            let report = &output.collection.activity_report;
            println!(
                "COLLECTION_COMPLETED elapsed_ms={} accelerator={} status={} extracted_frames={} pose_frames={} missing_frames={} avg_conf={:.4} avg_required_conf={:.4} segments_before_dedup={} unique_actions={} total_rep_candidates={} active_seconds={:.2} filtered_rest_seconds={:.2} filtered_low_conf_seconds={:.2} filtered_transition_seconds={:.2} p20={:.4} p90={:.4} threshold={:.4}",
                elapsed.as_millis(),
                stats.acceleration.badge_zh(),
                stats.acceleration.message_zh,
                stats.extracted_frames,
                stats.pose_frames,
                stats.missing_frames,
                stats.average_confidence,
                stats.average_required_confidence,
                report.candidate_segments_before_dedup,
                report.unique_action_count,
                report.total_rep_candidates,
                report.active_seconds,
                report.filtered_rest_seconds,
                report.filtered_low_confidence_seconds,
                report.filtered_transition_seconds,
                report.smoothed_energy_p20,
                report.smoothed_energy_p90,
                report.energy_threshold
            );
            for segment in &report.active_segments {
                println!(
                    "ACTIVE_SEGMENT index={} start={:.2} end={:.2} mean_energy={:.3} reps={}",
                    segment.index,
                    segment.start_sec,
                    segment.end_sec,
                    segment.mean_energy,
                    segment.rep_count
                );
            }
            let mut written = 0usize;
            if let Some(dir) = &args.output_dir
                && let Err(error) = std::fs::create_dir_all(dir)
            {
                eprintln!("OUTPUT_DIR_FAILED: {error}");
                std::process::exit(1);
            }
            for cluster in &output.collection.clusters {
                let spans = cluster
                    .occurrences
                    .iter()
                    .map(|item| {
                        format!(
                            "{}–{}",
                            format_time_range(item.start_sec),
                            format_time_range(item.end_sec)
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(",");
                println!(
                    "CLUSTER index={} name={} occurrences={} reps_estimate={} spans={} primary_role={:?}",
                    cluster.index + 1,
                    cluster.suggested_name,
                    cluster.occurrences.len(),
                    cluster.total_reps_estimate,
                    spans,
                    cluster.primary_role
                );
                for rep in &cluster.best_reps {
                    let validation = rep.clip.validate();
                    if let Err(error) = &validation {
                        eprintln!("CLIP_INVALID: {error}");
                        std::process::exit(1);
                    }
                    let (non_finite, reverse_elbows, reverse_knees) = final_clip_checks(&rep.clip);
                    println!(
                        "REP cluster={} rank={} start={:.2} end={:.2} cycle_seconds={:.3} quality={:.4} mean_conf={:.3} min_conf={:.3} amplitude={:.3} completeness={:.3} rhythm={:.3} seam_deg={:.3} clamp_ratio={:.3} keyframes={} nonfinite={} reverse_elbows={} reverse_knees={}",
                        cluster.index + 1,
                        rep.rank + 1,
                        rep.start_sec,
                        rep.end_sec,
                        rep.cycle_seconds,
                        rep.quality.quality,
                        rep.quality.mean_confidence,
                        rep.quality.min_confidence,
                        rep.quality.amplitude_rad,
                        rep.quality.completeness,
                        rep.quality.rhythm,
                        rep.quality.seam_angle_degrees,
                        rep.quality.clamp_ratio,
                        rep.clip.keyframes.len(),
                        non_finite,
                        reverse_elbows,
                        reverse_knees
                    );
                    if let Some(dir) = &args.output_dir {
                        let path = dir.join(format!(
                            "cluster{}_rep{}.rmotion",
                            cluster.index + 1,
                            rep.rank + 1
                        ));
                        if let Err(error) = rep.clip.write_file(&path) {
                            eprintln!("WRITE_FAILED: {error}");
                            std::process::exit(1);
                        }
                        written += 1;
                    }
                }
            }
            if written > 0 {
                println!("WROTE_COLLECTION_CLIPS count={written}");
            }
        }
        ExtractionEvent::Progress(_) => unreachable!(),
    }
}
