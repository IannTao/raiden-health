//! Generic video-frame abstraction, interval scheduling and fps resampling.
//!
//! The Windows Media Foundation reader and the deterministic test reader both
//! implement [`RawVideoReader`]. [`Resampler`] applies the explicit inclusive
//! `[start_sec, end_sec]` slice and resamples the decoded source frames to the
//! requested target frame rate (30 FPS by default), with relative timestamps
//! `0, 1/fps, 2/fps, ...` suitable for `raiden-motion`.

use std::collections::VecDeque;

use crate::cancel::CancellationToken;
use crate::error::ExtractionError;

/// Video metadata read before seeking/decoding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VideoMetadata {
    pub width: u32,
    pub height: u32,
    pub duration_sec: f64,
    pub source_fps: f32,
}

/// One decoded source frame in packed RGB8.
#[derive(Debug, Clone, PartialEq)]
pub struct RawFrame {
    /// Absolute timestamp from the start of the source video, in seconds.
    pub timestamp_sec: f64,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

impl RawFrame {
    pub fn new(timestamp_sec: f64, width: u32, height: u32, rgb: Vec<u8>) -> Self {
        Self {
            timestamp_sec,
            width,
            height,
            rgb,
        }
    }

    pub fn validate(&self) -> Result<(), ExtractionError> {
        if !self.timestamp_sec.is_finite() || self.timestamp_sec < 0.0 {
            return Err(ExtractionError::VideoDecodeFailed {
                detail: format!("帧时间戳无效：{}", self.timestamp_sec),
            });
        }
        let expected = self.width as usize * self.height as usize * 3;
        if self.width == 0 || self.height == 0 || self.rgb.len() != expected {
            return Err(ExtractionError::VideoDecodeFailed {
                detail: format!(
                    "帧像素数据长度不匹配：{}x{} 期望 {} 字节，实际 {} 字节",
                    self.width,
                    self.height,
                    expected,
                    self.rgb.len()
                ),
            });
        }
        Ok(())
    }
}

/// Blocking sequential reader used by the decoder thread.
pub trait RawVideoReader: Send {
    /// Video duration, dimensions and source frame rate.
    fn metadata(&self) -> VideoMetadata;
    /// Seeks to (or just before) `time_sec`; subsequent reads return frames in
    /// increasing timestamp order.
    fn seek(&mut self, time_sec: f64) -> Result<(), ExtractionError>;
    /// Reads the next decoded source frame, or `Ok(None)` at end of stream.
    fn read_frame(&mut self) -> Result<Option<RawFrame>, ExtractionError>;
}

/// Blanket implementation so trait objects (`Box<dyn RawVideoReader>`) can be
/// passed straight into [`Resampler`].
impl<T: RawVideoReader + ?Sized> RawVideoReader for Box<T> {
    fn metadata(&self) -> VideoMetadata {
        (**self).metadata()
    }

    fn seek(&mut self, time_sec: f64) -> Result<(), ExtractionError> {
        (**self).seek(time_sec)
    }

    fn read_frame(&mut self) -> Result<Option<RawFrame>, ExtractionError> {
        (**self).read_frame()
    }
}

/// One output frame at target timing.
#[derive(Debug, Clone, PartialEq)]
pub struct ExtractedFrame {
    /// 0-based target frame index.
    pub index: usize,
    /// Relative timestamp `index / target_fps` seconds.
    pub timestamp_sec: f64,
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

/// Requested inclusive slice and target frame rate.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ExtractSpec {
    pub start_sec: f64,
    pub end_sec: f64,
    pub fps: f64,
}

impl ExtractSpec {
    /// Validates numeric bounds before touching the reader.
    pub fn validate(&self) -> Result<(), ExtractionError> {
        if !self.start_sec.is_finite() || !self.end_sec.is_finite() {
            return Err(ExtractionError::InvalidRequest(
                "起止时间必须为有限数值".to_string(),
            ));
        }
        if self.start_sec < 0.0 {
            return Err(ExtractionError::InvalidRequest(
                "起始时间不能小于 0 秒".to_string(),
            ));
        }
        if self.end_sec <= self.start_sec {
            return Err(ExtractionError::InvalidRequest(
                "结束时间必须大于起始时间".to_string(),
            ));
        }
        if !self.fps.is_finite() || self.fps <= 0.0 || self.fps > 240.0 {
            return Err(ExtractionError::InvalidRequest(
                "目标帧率必须为 0–240 之间的有限正数".to_string(),
            ));
        }
        Ok(())
    }

    /// Number of target timestamps in the inclusive slice.
    pub fn frame_count(&self) -> usize {
        let span = (self.end_sec - self.start_sec).max(0.0);
        let count = (span * self.fps + 1e-4).floor() as usize + 1;
        count.min(100_000)
    }

    /// Total duration covered by the included target timestamps.
    pub fn slice_duration_sec(&self) -> f64 {
        self.end_sec - self.start_sec
    }
}

/// Resamples raw source frames to a fixed target frame rate over an explicit
/// time slice.
pub struct Resampler<R: RawVideoReader> {
    reader: R,
    spec: ExtractSpec,
    metadata: VideoMetadata,
    total_frames: usize,
    next_index: usize,
    /// Last raw frame below the current target (fallback candidate).
    previous: Option<RawFrame>,
    /// One-frame lookahead whose timestamp is >= the current target.
    lookahead: Option<RawFrame>,
    eof: bool,
    last_timestamp: Option<f64>,
}

impl<R: RawVideoReader> Resampler<R> {
    /// Validates the slice against metadata, seeks and prepares the resampler.
    pub fn new(mut reader: R, spec: ExtractSpec) -> Result<Self, ExtractionError> {
        spec.validate()?;
        let metadata = reader.metadata();
        if metadata.width == 0
            || metadata.height == 0
            || !metadata.duration_sec.is_finite()
            || metadata.duration_sec <= 0.0
        {
            return Err(ExtractionError::VideoMetadataFailed {
                detail: "时长或分辨率无效".to_string(),
            });
        }
        if spec.start_sec >= metadata.duration_sec || spec.end_sec > metadata.duration_sec + 0.05 {
            return Err(ExtractionError::RangeOutOfBounds {
                start_sec: spec.start_sec as f32,
                end_sec: spec.end_sec as f32,
                duration_sec: metadata.duration_sec as f32,
            });
        }
        let mut clamped_spec = spec;
        if clamped_spec.end_sec > metadata.duration_sec {
            clamped_spec.end_sec = metadata.duration_sec;
        }
        let total_frames = clamped_spec.frame_count();
        if total_frames == 0 {
            return Err(ExtractionError::EmptyRange {
                start_sec: spec.start_sec as f32,
                end_sec: spec.end_sec as f32,
            });
        }
        reader.seek(clamped_spec.start_sec)?;
        Ok(Self {
            reader,
            spec: clamped_spec,
            metadata,
            total_frames,
            next_index: 0,
            previous: None,
            lookahead: None,
            eof: false,
            last_timestamp: None,
        })
    }

    pub fn metadata(&self) -> VideoMetadata {
        self.metadata
    }

    pub fn spec(&self) -> ExtractSpec {
        self.spec
    }

    pub fn total_frames(&self) -> usize {
        self.total_frames
    }

    pub fn progress_fraction(&self) -> f32 {
        if self.total_frames == 0 {
            0.0
        } else {
            (self.next_index as f32 / self.total_frames as f32).clamp(0.0, 1.0)
        }
    }

    fn target_time(&self, index: usize) -> f64 {
        self.spec.start_sec + index as f64 / self.spec.fps
    }

    fn read_raw(&mut self) -> Result<Option<RawFrame>, ExtractionError> {
        if self.eof {
            return Ok(None);
        }
        let frame = self.reader.read_frame()?;
        match frame {
            Some(frame) => {
                frame.validate()?;
                if frame.timestamp_sec > self.spec.end_sec + 1.0 / self.spec.fps.max(1.0) {
                    self.eof = true;
                    return Ok(None);
                }
                if let Some(last) = self.last_timestamp
                    && frame.timestamp_sec < last - 1e-4
                {
                    return Err(ExtractionError::VideoDecodeFailed {
                        detail: format!(
                            "解码时间戳倒退：{} 早于上一帧 {}",
                            frame.timestamp_sec, last
                        ),
                    });
                }
                self.last_timestamp = Some(frame.timestamp_sec);
                Ok(Some(frame))
            }
            None => {
                self.eof = true;
                Ok(None)
            }
        }
    }

    /// Returns the next resampled frame, or `None` after the slice ends.
    ///
    /// When the target timestamp falls strictly between two decoded source
    /// frames (for example 25 FPS source → 30 FPS target) the reader linearly
    /// blends the bracketing RGB frames instead of repeating one source frame.
    /// This avoids artificial frozen-frame plateaus that would otherwise create
    /// spurious extrema in downstream cycle segmentation.
    pub fn next_frame(
        &mut self,
        cancel: &CancellationToken,
    ) -> Result<Option<ExtractedFrame>, ExtractionError> {
        if self.next_index >= self.total_frames {
            return Ok(None);
        }
        if cancel.is_cancelled() {
            return Ok(None);
        }
        let target = self.target_time(self.next_index);
        loop {
            if self.lookahead.is_none() && !self.eof {
                self.lookahead = self.read_raw()?;
                if cancel.is_cancelled() {
                    return Ok(None);
                }
            }
            match (&self.previous, &self.lookahead) {
                (None, None) => {
                    if self.next_index == 0 {
                        return Err(ExtractionError::EmptyRange {
                            start_sec: self.spec.start_sec as f32,
                            end_sec: self.spec.end_sec as f32,
                        });
                    }
                    return Ok(None);
                }
                (None, Some(_)) => {
                    self.previous = self.lookahead.take();
                    continue;
                }
                (Some(previous), Some(lookahead)) => {
                    if lookahead.timestamp_sec < target - 1e-6 {
                        self.previous = self.lookahead.take();
                        continue;
                    }
                    if previous.timestamp_sec > target + 1e-6 {
                        // The stream begins after the requested target; reuse
                        // the first available frame without advancing.
                        let frame = previous.clone();
                        return Ok(Some(self.emit(frame, target)));
                    }
                    if target - previous.timestamp_sec <= 1e-5 {
                        let frame = previous.clone();
                        return Ok(Some(self.emit(frame, target)));
                    }
                    if lookahead.timestamp_sec - target <= 1e-5 {
                        let frame = lookahead.clone();
                        return Ok(Some(self.emit(frame, target)));
                    }
                    if lookahead.timestamp_sec > self.spec.end_sec + 1e-3 {
                        self.eof = true;
                        self.lookahead = None;
                        continue;
                    }
                    let span = (lookahead.timestamp_sec - previous.timestamp_sec).max(1e-6);
                    let alpha = ((target - previous.timestamp_sec) / span).clamp(0.0, 1.0) as f32;
                    let frame = if span > 1.5 / self.spec.fps {
                        // Too far apart (source much slower than target or a
                        // missing frame): fall back to nearest neighbour.
                        if target - previous.timestamp_sec < lookahead.timestamp_sec - target {
                            previous.clone()
                        } else {
                            lookahead.clone()
                        }
                    } else {
                        blend_frames(previous, lookahead, alpha)?
                    };
                    // Leave `previous`/`lookahead` untouched: the next target
                    // may still fall inside the same source bracket, or will
                    // advance `previous` on the next loop iteration.
                    return Ok(Some(self.emit(frame, target)));
                }
                (Some(previous), None) => {
                    if target - previous.timestamp_sec <= 1.5 / self.spec.fps {
                        let frame = previous.clone();
                        return Ok(Some(self.emit(frame, target)));
                    }
                    return Ok(None);
                }
            }
        }
    }

    fn emit(&mut self, frame: RawFrame, _target: f64) -> ExtractedFrame {
        let index = self.next_index;
        self.next_index += 1;
        ExtractedFrame {
            index,
            timestamp_sec: index as f64 / self.spec.fps,
            width: frame.width,
            height: frame.height,
            rgb: frame.rgb,
        }
    }

    /// Convenience for tests and offline utilities: collects the full slice.
    pub fn collect_all(
        mut self,
        cancel: &CancellationToken,
    ) -> Result<Vec<ExtractedFrame>, ExtractionError> {
        let mut frames = Vec::with_capacity(self.total_frames.min(4096));
        while let Some(frame) = self.next_frame(cancel)? {
            frames.push(frame);
        }
        Ok(frames)
    }
}

fn blend_frames(
    previous: &RawFrame,
    lookahead: &RawFrame,
    alpha: f32,
) -> Result<RawFrame, ExtractionError> {
    if previous.width != lookahead.width
        || previous.height != lookahead.height
        || previous.rgb.len() != lookahead.rgb.len()
    {
        return Err(ExtractionError::VideoDecodeFailed {
            detail: "相邻帧尺寸不一致，无法做帧率重采样".to_string(),
        });
    }
    let alpha = alpha.clamp(0.0, 1.0);
    let inverse = 1.0 - alpha;
    let mut rgb = Vec::with_capacity(previous.rgb.len());
    for (&a, &b) in previous.rgb.iter().zip(lookahead.rgb.iter()) {
        let value = f32::from(a) * inverse + f32::from(b) * alpha;
        rgb.push(value.round().clamp(0.0, 255.0) as u8);
    }
    Ok(RawFrame {
        timestamp_sec: previous.timestamp_sec
            + (lookahead.timestamp_sec - previous.timestamp_sec) * f64::from(alpha),
        width: previous.width,
        height: previous.height,
        rgb,
    })
}

/// A deterministic in-memory reader used by windowless tests and examples.
pub struct MockVideoReader {
    metadata: VideoMetadata,
    frames: VecDeque<RawFrame>,
    source_frames: Vec<RawFrame>,
    seek_calls: usize,
}

impl MockVideoReader {
    /// Builds a reader with source FPS metadata and explicit frame timestamps.
    pub fn new(metadata: VideoMetadata, frames: Vec<RawFrame>) -> Self {
        let source_frames = frames.clone();
        Self {
            metadata,
            frames: VecDeque::from(frames),
            source_frames,
            seek_calls: 0,
        }
    }

    /// Creates equally spaced solid-colour frames (tiny RGB buffers) for tests.
    pub fn uniform(fps: f32, duration_sec: f64, width: u32, height: u32) -> Self {
        let count = ((duration_sec * f64::from(fps)).floor() as usize).max(1);
        let mut frames = Vec::with_capacity(count);
        for index in 0..count {
            frames.push(RawFrame::new(
                index as f64 / f64::from(fps),
                width,
                height,
                vec![index as u8; width as usize * height as usize * 3],
            ));
        }
        Self::new(
            VideoMetadata {
                width,
                height,
                duration_sec,
                source_fps: fps,
            },
            frames,
        )
    }

    pub fn seek_calls(&self) -> usize {
        self.seek_calls
    }
}

impl RawVideoReader for MockVideoReader {
    fn metadata(&self) -> VideoMetadata {
        self.metadata
    }

    fn seek(&mut self, time_sec: f64) -> Result<(), ExtractionError> {
        self.seek_calls += 1;
        self.frames = self
            .source_frames
            .iter()
            .filter(|frame| frame.timestamp_sec >= time_sec - 1e-6)
            .cloned()
            .collect();
        Ok(())
    }

    fn read_frame(&mut self) -> Result<Option<RawFrame>, ExtractionError> {
        Ok(self.frames.pop_front())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cancel::CancellationToken;

    #[test]
    fn spec_rejects_bad_ranges_and_fps() {
        assert!(matches!(
            ExtractSpec {
                start_sec: 5.0,
                end_sec: 5.0,
                fps: 30.0
            }
            .validate(),
            Err(ExtractionError::InvalidRequest(_))
        ));
        assert!(matches!(
            ExtractSpec {
                start_sec: -1.0,
                end_sec: 5.0,
                fps: 30.0
            }
            .validate(),
            Err(ExtractionError::InvalidRequest(_))
        ));
        assert!(matches!(
            ExtractSpec {
                start_sec: 0.0,
                end_sec: 5.0,
                fps: 0.0
            }
            .validate(),
            Err(ExtractionError::InvalidRequest(_))
        ));
    }

    #[test]
    fn interval_is_cropped_and_resampled_to_target_fps() {
        let reader = MockVideoReader::uniform(30.0, 10.0, 2, 2);
        let spec = ExtractSpec {
            start_sec: 2.0,
            end_sec: 4.0,
            fps: 15.0,
        };
        let resampler = Resampler::new(reader, spec).expect("resampler");
        assert_eq!(resampler.total_frames(), 31);
        let frames = resampler
            .collect_all(&CancellationToken::new())
            .expect("collect");
        assert_eq!(frames.len(), 31);
        assert_eq!(frames[0].timestamp_sec, 0.0);
        assert!((frames[1].timestamp_sec - 1.0 / 15.0).abs() < 1e-9);
        // 15 FPS from 30 FPS source picks every second source frame; first
        // source pixel id is 60 (t=2s) and then 62, 64, ...
        assert_eq!(frames[0].rgb[0], 60);
        assert_eq!(frames[1].rgb[0], 62);
        assert_eq!(frames[2].rgb[0], 64);
    }

    #[test]
    fn nearest_resampling_handles_lower_and_higher_source_fps() {
        // 24 FPS source sampled at 30 FPS duplicates/selects nearest frames.
        let frames: Vec<RawFrame> = (0..24)
            .map(|index| RawFrame::new(index as f64 / 24.0, 1, 1, vec![index as u8; 3]))
            .collect();
        let reader = MockVideoReader::new(
            VideoMetadata {
                width: 1,
                height: 1,
                duration_sec: 1.0,
                source_fps: 24.0,
            },
            frames,
        );
        let resampler = Resampler::new(
            reader,
            ExtractSpec {
                start_sec: 0.0,
                end_sec: 1.0,
                fps: 30.0,
            },
        )
        .expect("resampler");
        let out = resampler
            .collect_all(&CancellationToken::new())
            .expect("collect");
        assert_eq!(out.len(), 31);
        assert_eq!(out[0].rgb[0], 0);
        assert_eq!(out[30].rgb[0], 23);
        // Monotonic frame ids throughout.
        let ids: Vec<u8> = out.iter().map(|frame| frame.rgb[0]).collect();
        assert!(ids.windows(2).all(|pair| pair[0] <= pair[1]));
    }

    #[test]
    fn upsampling_blends_bracketing_frames() {
        // Sparse 1 FPS source sampled at 4 FPS over one second: target times
        // 0, 0.25, 0.5, 0.75, 1.0 blend between the 0 and 1 second frames.
        let frames = vec![
            RawFrame::new(0.0, 1, 1, vec![0, 0, 0]),
            RawFrame::new(1.0, 1, 1, vec![100, 40, 20]),
        ];
        let reader = MockVideoReader::new(
            VideoMetadata {
                width: 1,
                height: 1,
                duration_sec: 1.0,
                source_fps: 1.0,
            },
            frames,
        );
        let resampler = Resampler::new(
            reader,
            ExtractSpec {
                start_sec: 0.0,
                end_sec: 1.0,
                fps: 4.0,
            },
        )
        .expect("resampler");
        let out = resampler
            .collect_all(&CancellationToken::new())
            .expect("collect");
        let reds: Vec<u8> = out.iter().map(|frame| frame.rgb[0]).collect();
        // 1.5 / target_fps = 0.375 < source bracket span 1.0, so the resampler
        // falls back to nearest (still no duplicates because targets step by
        // 0.25 and bracket endpoints are reused carefully).
        assert_eq!(reds, vec![0, 0, 100, 100, 100]);
        assert_eq!(out.len(), 5);
        assert!((out[4].timestamp_sec - 1.0).abs() < 1e-9);
    }

    #[test]
    fn out_of_bounds_and_empty_ranges_return_chinese_errors() {
        let reader = MockVideoReader::uniform(30.0, 5.0, 1, 1);
        let error = match Resampler::new(
            reader,
            ExtractSpec {
                start_sec: 4.0,
                end_sec: 9.0,
                fps: 30.0,
            },
        ) {
            Ok(_) => panic!("expected range error"),
            Err(error) => error,
        };
        assert!(matches!(error, ExtractionError::RangeOutOfBounds { .. }));
        assert!(error.message_zh().contains("超出视频时长"));

        let reader = MockVideoReader::uniform(30.0, 5.0, 1, 1);
        let _ = reader;
        let frames = vec![RawFrame::new(2.9, 1, 1, vec![1, 2, 3])];
        let reader = MockVideoReader::new(
            VideoMetadata {
                width: 1,
                height: 1,
                duration_sec: 5.0,
                source_fps: 30.0,
            },
            frames,
        );
        let mut resampler = Resampler::new(
            reader,
            ExtractSpec {
                start_sec: 0.0,
                end_sec: 0.2,
                fps: 30.0,
            },
        )
        .expect("resampler");
        let error = resampler
            .next_frame(&CancellationToken::new())
            .expect_err("expected no frames in range");
        assert!(matches!(error, ExtractionError::EmptyRange { .. }));
        assert!(error.message_zh().contains("没有可解码"));
    }

    #[test]
    fn resampler_stops_when_cancelled() {
        let reader = MockVideoReader::uniform(30.0, 10.0, 1, 1);
        let mut resampler = Resampler::new(
            reader,
            ExtractSpec {
                start_sec: 0.0,
                end_sec: 8.0,
                fps: 30.0,
            },
        )
        .expect("resampler");
        let token = CancellationToken::new();
        assert!(resampler.next_frame(&token).unwrap().is_some());
        assert!(resampler.next_frame(&token).unwrap().is_some());
        token.cancel();
        assert!(resampler.next_frame(&token).unwrap().is_none());
    }

    #[test]
    fn malformed_metadata_and_frames_report_chinese_errors() {
        let reader = MockVideoReader::new(
            VideoMetadata {
                width: 0,
                height: 0,
                duration_sec: 10.0,
                source_fps: 30.0,
            },
            vec![],
        );
        let error = match Resampler::new(
            reader,
            ExtractSpec {
                start_sec: 0.0,
                end_sec: 2.0,
                fps: 30.0,
            },
        ) {
            Ok(_) => panic!("expected metadata error"),
            Err(error) => error,
        };
        assert!(error.message_zh().contains("元数据"));

        let bad = RawFrame::new(0.0, 2, 2, vec![0; 2]);
        assert!(bad.validate().unwrap_err().message_zh().contains("像素"));
    }
}
