//! Builds the synthetic knee-inward benchmark frames from the committed
//! public-domain standard frames.
//!
//! The warp is a per-row horizontal squeeze centred on the knee height, so the
//! feet and torso stay put while the knees move toward the body midline. This is
//! a synthetic benchmark variant derived from real footage (not a recording of
//! a person with knee valgus); see `benchmarks/squat/README.md`.
//!
//! ```powershell
//! cargo run -p raiden-app --example squat_warp -- `
//!   --keypoints benchmarks/squat/standard-source.keypoints.json `
//!   --frames benchmarks/squat/frames `
//!   --out benchmarks/squat/frames-valgus --amount 0.6
//! ```

use std::path::PathBuf;

use image::RgbImage;
use serde::Deserialize;

#[derive(Deserialize)]
struct Dump {
    frames: Vec<DumpFrame>,
}

#[derive(Deserialize)]
struct DumpFrame {
    #[serde(default)]
    keypoints: Vec<DumpKeypoint>,
}

#[derive(Deserialize)]
struct DumpKeypoint {
    x: f32,
    y: f32,
}

fn main() {
    let options = Options::from_args();
    let text = std::fs::read_to_string(&options.keypoints).expect("read keypoints");
    let dump: Dump = serde_json::from_str(&text).expect("parse keypoints");
    std::fs::create_dir_all(&options.out).expect("create output directory");

    let baseline = Baseline::from_frames(&dump.frames);
    for (index, frame) in dump.frames.iter().enumerate() {
        let path = options
            .frames
            .join(format!("standard_{:04}.jpg", index + 1));
        let image = image::open(&path).expect("open source frame").to_rgb8();
        let depth = baseline.depth(frame);
        let warped = warp(&image, frame, options.amount * depth);
        let output = options.out.join(format!("valgus_{:04}.jpg", index + 1));
        warped.save(&output).expect("save warped frame");
    }
    println!(
        "warped {} frames into {}",
        dump.frames.len(),
        options.out.display()
    );
}

struct Baseline {
    standing_hip_y: f32,
    hip_knee_span: f32,
}

impl Baseline {
    fn from_frames(frames: &[DumpFrame]) -> Self {
        let usable: Vec<&DumpFrame> = frames
            .iter()
            .filter(|frame| frame.keypoints.len() >= 17)
            .take(5)
            .collect();
        if usable.is_empty() {
            return Self {
                standing_hip_y: 0.5,
                hip_knee_span: 0.2,
            };
        }
        let count = usable.len() as f32;
        Self {
            standing_hip_y: usable.iter().map(|frame| hip_y(frame)).sum::<f32>() / count,
            hip_knee_span: usable
                .iter()
                .map(|frame| knee_y(frame) - hip_y(frame))
                .sum::<f32>()
                / count,
        }
    }

    fn depth(&self, frame: &DumpFrame) -> f32 {
        if frame.keypoints.len() < 17 || self.hip_knee_span <= 1e-3 {
            return 0.0;
        }
        ((hip_y(frame) - self.standing_hip_y) / self.hip_knee_span).clamp(0.0, 1.2)
    }
}

fn hip_y(frame: &DumpFrame) -> f32 {
    (frame.keypoints[11].y + frame.keypoints[12].y) * 0.5
}

fn knee_y(frame: &DumpFrame) -> f32 {
    (frame.keypoints[13].y + frame.keypoints[14].y) * 0.5
}

fn warp(image: &RgbImage, frame: &DumpFrame, amount: f32) -> RgbImage {
    if frame.keypoints.len() < 17 || amount <= 0.0 {
        return image.clone();
    }
    let width = image.width() as f32;
    let height = image.height() as f32;
    let left_hip = &frame.keypoints[11];
    let right_hip = &frame.keypoints[12];
    let left_knee = &frame.keypoints[13];
    let right_knee = &frame.keypoints[14];
    let left_ankle = &frame.keypoints[15];
    let right_ankle = &frame.keypoints[16];

    let center_x = ((left_hip.x + right_hip.x) * 0.5 * width).clamp(0.0, width - 1.0);
    let knee_y = (left_knee.y + right_knee.y) * 0.5 * height;
    let ankle_y = (left_ankle.y + right_ankle.y) * 0.5 * height;
    let hip_y = (left_hip.y + right_hip.y) * 0.5 * height;
    let leg_length = (ankle_y - hip_y).max(1.0);
    let sigma = (leg_length * 0.26).max(6.0);

    let mut output = RgbImage::new(image.width(), image.height());
    for y in 0..image.height() {
        let distance = (y as f32 - knee_y) / sigma;
        let squeeze = 1.0 - amount * (-0.5 * distance * distance).exp();
        let squeeze = squeeze.clamp(0.6, 1.0);
        for x in 0..image.width() {
            let source_x = center_x + (x as f32 - center_x) / squeeze;
            let source_x = source_x.clamp(0.0, width - 1.0);
            let pixel = bilinear(image, source_x, y as f32);
            output.put_pixel(x, y, pixel);
        }
    }
    output
}

fn bilinear(image: &RgbImage, x: f32, y: f32) -> image::Rgb<u8> {
    let width = image.width();
    let height = image.height();
    let x0 = x.floor().clamp(0.0, (width - 1) as f32) as u32;
    let y0 = y.floor().clamp(0.0, (height - 1) as f32) as u32;
    let x1 = (x0 + 1).min(width - 1);
    let y1 = (y0 + 1).min(height - 1);
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;
    let blend = |a: u8, b: u8, c: u8, d: u8| {
        let top = a as f32 + (b as f32 - a as f32) * fx;
        let bottom = c as f32 + (d as f32 - c as f32) * fx;
        (top + (bottom - top) * fy).round().clamp(0.0, 255.0) as u8
    };
    let p00 = image.get_pixel(x0, y0);
    let p10 = image.get_pixel(x1, y0);
    let p01 = image.get_pixel(x0, y1);
    let p11 = image.get_pixel(x1, y1);
    image::Rgb([
        blend(p00[0], p10[0], p01[0], p11[0]),
        blend(p00[1], p10[1], p01[1], p11[1]),
        blend(p00[2], p10[2], p01[2], p11[2]),
    ])
}

struct Options {
    keypoints: PathBuf,
    frames: PathBuf,
    out: PathBuf,
    amount: f32,
}

impl Options {
    fn from_args() -> Self {
        let mut options = Self {
            keypoints: PathBuf::from("benchmarks/squat/standard-source.keypoints.json"),
            frames: PathBuf::from("benchmarks/squat/frames"),
            out: PathBuf::from("benchmarks/squat/frames-valgus"),
            amount: 0.6,
        };
        let mut args = std::env::args().skip(1);
        while let Some(argument) = args.next() {
            match argument.as_str() {
                "--keypoints" => {
                    options.keypoints = args.next().map(PathBuf::from).unwrap_or_default()
                }
                "--frames" => options.frames = args.next().map(PathBuf::from).unwrap_or_default(),
                "--out" => options.out = args.next().map(PathBuf::from).unwrap_or_default(),
                "--amount" => {
                    options.amount = args
                        .next()
                        .and_then(|value| value.parse().ok())
                        .unwrap_or(0.6)
                }
                "--help" | "-h" => {
                    println!(
                        "squat_warp [--keypoints FILE] [--frames DIR] [--out DIR] [--amount 0..0.8]"
                    );
                    std::process::exit(0);
                }
                other => eprintln!("ignoring unknown argument {other}"),
            }
        }
        options
    }
}
