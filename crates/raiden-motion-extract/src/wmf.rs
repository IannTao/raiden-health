//! Windows Media Foundation offline video reader.
//!
//! Uses `IMFSourceReader` (system component, no bundled ffmpeg) to read common
//! `.mp4`/`.mov` containers, request RGB32 decoded frames and seek to an
//! explicit timestamp. Every COM/Media Foundation resource is owned by the
//! reader and released when the reader is dropped (at worker cancellation or
//! completion).

use std::path::Path;
use std::ptr;

use windows::Win32::Media::MediaFoundation::{
    IMFAttributes, IMFMediaBuffer, IMFSample, IMFSourceReader, MF_MT_DEFAULT_STRIDE,
    MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_MAJOR_TYPE, MF_MT_SUBTYPE, MF_PD_DURATION,
    MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING,
    MF_SOURCE_READER_FIRST_VIDEO_STREAM, MF_SOURCE_READER_MEDIASOURCE,
    MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED, MF_SOURCE_READERF_ENDOFSTREAM,
    MF_SOURCE_READERF_ERROR, MF_VERSION, MFCreateAttributes, MFCreateMediaType,
    MFCreateSourceReaderFromURL, MFMediaType_Video, MFSTARTUP_LITE, MFShutdown, MFStartup,
    MFVideoFormat_RGB32,
};
use windows::Win32::System::Com::StructuredStorage::PROPVARIANT;
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};
use windows::Win32::System::Variant::VT_I8;
use windows::core::{GUID, HSTRING};

use crate::error::ExtractionError;
use crate::video::{RawFrame, RawVideoReader, VideoMetadata};

const VIDEO_STREAM: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ALL_STREAMS: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;
const MEDIA_SOURCE: u32 = MF_SOURCE_READER_MEDIASOURCE.0 as u32;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn new() -> Result<Self, ExtractionError> {
        // SAFETY: CoInitializeEx with a null reserved pointer and MTA is a
        // documented per-thread COM initialization call.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_ok() {
            Ok(Self { initialized: true })
        } else if hr.0 == RPC_E_CHANGED_MODE {
            // Another library already initialized this thread in an STA; COM
            // is still usable for the source reader.
            Ok(Self { initialized: false })
        } else {
            Err(ExtractionError::VideoOpenFailed {
                detail: format!("COM 初始化失败（HRESULT 0x{:08X}）", hr.0 as u32),
            })
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: balances the successful CoInitializeEx in ComGuard::new.
            unsafe { CoUninitialize() };
        }
    }
}

struct MfGuard;

impl MfGuard {
    fn new() -> Result<Self, ExtractionError> {
        // SAFETY: Media Foundation startup is process-wide reference counted;
        // MFShutdown is called in Drop for every successful MFStartup.
        unsafe { MFStartup(MF_VERSION, MFSTARTUP_LITE) }.map_err(|error| {
            ExtractionError::VideoOpenFailed {
                detail: format!("Media Foundation 初始化失败：{error}"),
            }
        })?;
        Ok(Self)
    }
}

impl Drop for MfGuard {
    fn drop(&mut self) {
        // SAFETY: balances MFStartup from MfGuard::new.
        let _ = unsafe { MFShutdown() };
    }
}

fn propvariant_u64(value: &PROPVARIANT) -> u64 {
    // SAFETY: callers only read u64-valued presentation attributes
    // (MF_PD_DURATION); the union field is the matching variant payload.
    unsafe { value.Anonymous.Anonymous.Anonymous.uhVal }
}

fn make_time_propvariant(value: u64) -> PROPVARIANT {
    let mut prop = PROPVARIANT::default();
    // SAFETY: initialize the union tag then write the matching i64 payload.
    // IMFSourceReader::SetCurrentPosition expects VT_I8 in 100 ns units.
    unsafe {
        let inner = &mut *prop.Anonymous.Anonymous;
        inner.vt = VT_I8;
        inner.Anonymous.hVal = value as i64;
    }
    prop
}

/// Media Foundation-backed sequential RGB frame reader.
pub struct WmfVideoReader {
    reader: Option<IMFSourceReader>,
    metadata: VideoMetadata,
    stride: i32,
    _mf: MfGuard,
    _com: ComGuard,
}

// SAFETY: the COM `IMFSourceReader` is created, used and dropped exclusively
// inside the worker's decoder thread; moving the Rust wrapper into that thread
// before any COM call is safe. The MTA apartment is initialized in `open`.
unsafe impl Send for WmfVideoReader {}

impl WmfVideoReader {
    /// Opens a local video file, reads duration/resolution/source FPS metadata
    /// and switches the output media type to RGB32.
    pub fn open(path: &Path) -> Result<Self, ExtractionError> {
        let metadata =
            std::fs::metadata(path).map_err(|error| ExtractionError::VideoOpenFailed {
                detail: format!("无法访问 {}：{error}", path.display()),
            })?;
        if !metadata.is_file() {
            return Err(ExtractionError::VideoOpenFailed {
                detail: "路径不是普通视频文件".to_string(),
            });
        }
        let com = ComGuard::new()?;
        let mf = MfGuard::new()?;
        let mut attributes: Option<IMFAttributes> = None;
        // SAFETY: create a valid Media Foundation attribute store.
        unsafe { MFCreateAttributes(&mut attributes, 1) }.map_err(|error| {
            ExtractionError::VideoOpenFailed {
                detail: format!("创建 Media Foundation 属性失败：{error}"),
            }
        })?;
        let attributes = attributes.ok_or_else(|| ExtractionError::VideoOpenFailed {
            detail: "Media Foundation 未返回属性对象".to_string(),
        })?;
        // SAFETY: attribute key/value pair uses documented UUID and UINT32.
        unsafe { attributes.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1) }.map_err(
            |error| ExtractionError::VideoOpenFailed {
                detail: format!("配置视频解码器失败：{error}"),
            },
        )?;
        let url = HSTRING::from(path);
        // SAFETY: `url` and `attributes` are live for the duration of the call.
        let reader =
            unsafe { MFCreateSourceReaderFromURL(&url, &attributes) }.map_err(|error| {
                ExtractionError::VideoUnsupportedFormat {
                    detail: format!("Media Foundation 无法打开视频文件（{}）", error),
                }
            })?;
        // SAFETY: stream selection calls only mutate the source reader.
        unsafe {
            reader
                .SetStreamSelection(ALL_STREAMS, false)
                .map_err(|error| ExtractionError::VideoUnsupportedFormat {
                    detail: format!("无法选择视频流：{error}"),
                })?;
            reader
                .SetStreamSelection(VIDEO_STREAM, true)
                .map_err(|error| ExtractionError::VideoUnsupportedFormat {
                    detail: format!("视频文件缺少可解码的视频流：{error}"),
                })?;
        }
        // SAFETY: retrieve native video media type metadata from the reader.
        let native = unsafe { reader.GetNativeMediaType(VIDEO_STREAM, 0) }.map_err(|error| {
            ExtractionError::VideoUnsupportedFormat {
                detail: format!("无法读取视频流信息：{error}"),
            }
        })?;
        // SAFETY: GetUINT64 reads a UINT64-typed attribute.
        let frame_size = unsafe { native.GetUINT64(&MF_MT_FRAME_SIZE) }.map_err(|error| {
            ExtractionError::VideoMetadataFailed {
                detail: format!("缺少视频分辨率信息：{error}"),
            }
        })?;
        let width = (frame_size >> 32) as u32;
        let height = (frame_size & 0xffff_ffff) as u32;
        if width == 0 || height == 0 || width > 16_384 || height > 16_384 {
            return Err(ExtractionError::VideoMetadataFailed {
                detail: format!("视频分辨率异常：{width}×{height}"),
            });
        }
        // SAFETY: GetUINT64 reads the UINT64-typed frame-rate attribute.
        let frame_rate = unsafe { native.GetUINT64(&MF_MT_FRAME_RATE) }.map_err(|error| {
            ExtractionError::VideoMetadataFailed {
                detail: format!("缺少视频帧率信息：{error}"),
            }
        })?;
        let numerator = (frame_rate >> 32) as u32;
        let denominator = (frame_rate & 0xffff_ffff) as u32;
        let source_fps = if denominator > 0 && numerator > 0 {
            numerator as f32 / denominator as f32
        } else {
            0.0
        };
        // SAFETY: MF_PD_DURATION is a UINT64 presentation attribute in 100 ns units.
        let duration_prop =
            unsafe { reader.GetPresentationAttribute(MEDIA_SOURCE, &MF_PD_DURATION) }.map_err(
                |error| ExtractionError::VideoMetadataFailed {
                    detail: format!("无法读取视频时长：{error}"),
                },
            )?;
        let duration_sec = propvariant_u64(&duration_prop) as f64 / 1e7;
        if !duration_sec.is_finite() || duration_sec <= 0.0 {
            return Err(ExtractionError::VideoMetadataFailed {
                detail: format!("视频时长无效：{duration_sec}"),
            });
        }
        // SAFETY: creates a new empty Media Foundation media type object.
        let media_type = unsafe { MFCreateMediaType() }.map_err(|error| {
            ExtractionError::VideoUnsupportedFormat {
                detail: format!("创建 RGB32 输出格式失败：{error}"),
            }
        })?;
        // SAFETY: set major type and subtype GUIDs on the newly created type.
        unsafe {
            media_type
                .SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)
                .map_err(|error| ExtractionError::VideoUnsupportedFormat {
                    detail: format!("配置视频输出类型失败：{error}"),
                })?;
            media_type
                .SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)
                .map_err(|error| ExtractionError::VideoUnsupportedFormat {
                    detail: format!("配置 RGB32 输出格式失败：{error}"),
                })?;
        }
        // SAFETY: request decoder conversion to RGB32 on the selected stream.
        unsafe { reader.SetCurrentMediaType(VIDEO_STREAM, None, &media_type) }.map_err(
            |error| ExtractionError::VideoUnsupportedFormat {
                detail: format!(
                    "无法将视频解码为 RGB32（可能是编码/封装不受支持，HRESULT {}）",
                    error
                ),
            },
        )?;
        // SAFETY: read stride attribute from the negotiated RGB32 media type.
        let stride = unsafe { reader.GetCurrentMediaType(VIDEO_STREAM) }
            .ok()
            .and_then(|current| unsafe { current.GetUINT32(&MF_MT_DEFAULT_STRIDE) }.ok())
            .map(|value| value as i32)
            .filter(|value| *value != 0)
            .unwrap_or((width * 4) as i32);
        Ok(Self {
            reader: Some(reader),
            metadata: VideoMetadata {
                width,
                height,
                duration_sec,
                source_fps: if source_fps > 0.0 { source_fps } else { 30.0 },
            },
            stride,
            _mf: mf,
            _com: com,
        })
    }

    fn refresh_stride(&mut self) {
        let Some(reader) = &self.reader else {
            return;
        };
        // SAFETY: read stride attribute from the current RGB32 media type.
        if let Ok(current) = unsafe { reader.GetCurrentMediaType(VIDEO_STREAM) }
            // SAFETY: GetUINT32 reads the UINT32-typed stride attribute.
            && let Ok(value) = unsafe { current.GetUINT32(&MF_MT_DEFAULT_STRIDE) }
        {
            let stride = value as i32;
            if stride != 0 {
                self.stride = stride;
            }
        }
    }

    fn sample_to_rgb(&self, sample: &IMFSample) -> Result<Vec<u8>, ExtractionError> {
        // SAFETY: ConvertToContiguousBuffer returns a valid COM buffer for the
        // sample; any 2D buffer is copied into contiguous storage.
        let buffer: IMFMediaBuffer =
            unsafe { sample.ConvertToContiguousBuffer() }.map_err(|error| {
                ExtractionError::VideoDecodeFailed {
                    detail: format!("无法获取解码帧缓冲区：{error}"),
                }
            })?;
        let mut data_ptr: *mut u8 = ptr::null_mut();
        let mut current_length = 0u32;
        // SAFETY: Lock writes a buffer pointer and current length; matching
        // Unlock is always called before returning.
        unsafe { buffer.Lock(&mut data_ptr, None, Some(&mut current_length)) }.map_err(
            |error| ExtractionError::VideoDecodeFailed {
                detail: format!("无法锁定解码帧缓冲区：{error}"),
            },
        )?;
        let result = (|| -> Result<Vec<u8>, ExtractionError> {
            if data_ptr.is_null() || current_length == 0 {
                return Err(ExtractionError::VideoDecodeFailed {
                    detail: "解码帧为空".to_string(),
                });
            }
            let width = self.metadata.width as usize;
            let height = self.metadata.height as usize;
            let row_bytes = width * 4;
            let stride_abs = self.stride.unsigned_abs() as usize;
            let pitch = if stride_abs >= row_bytes {
                stride_abs
            } else {
                row_bytes
            };
            let required = pitch * height;
            if (current_length as usize) < required {
                return Err(ExtractionError::VideoDecodeFailed {
                    detail: format!(
                        "解码帧缓冲区过小：需要 {required} 字节，实际 {current_length} 字节"
                    ),
                });
            }
            // SAFETY: we just verified the locked buffer is at least `required`
            // bytes contiguous and keep the lock during the copy.
            let source = unsafe { std::slice::from_raw_parts(data_ptr, required) };
            let mut rgb = vec![0u8; width * height * 3];
            let bottom_up = self.stride < 0;
            if !bottom_up && pitch == row_bytes {
                // Fast packed top-down path (B, G, R, A in memory).
                let (pixels, _) = source.as_chunks::<4>();
                let (destinations, _) = rgb.as_chunks_mut::<3>();
                for (destination, pixel) in destinations.iter_mut().zip(pixels) {
                    destination[0] = pixel[2];
                    destination[1] = pixel[1];
                    destination[2] = pixel[0];
                }
            } else {
                for y in 0..height {
                    let source_row = if bottom_up { height - 1 - y } else { y };
                    let source_offset = source_row * pitch;
                    let target_offset = y * width * 3;
                    for x in 0..width {
                        let pixel = source_offset + x * 4;
                        // RGB32 little-endian memory order is B, G, R, A.
                        rgb[target_offset + x * 3] = source[pixel + 2];
                        rgb[target_offset + x * 3 + 1] = source[pixel + 1];
                        rgb[target_offset + x * 3 + 2] = source[pixel];
                    }
                }
            }
            Ok(rgb)
        })();
        // SAFETY: balances Lock above.
        let _ = unsafe { buffer.Unlock() };
        result
    }
}

impl RawVideoReader for WmfVideoReader {
    fn metadata(&self) -> VideoMetadata {
        self.metadata
    }

    fn seek(&mut self, time_sec: f64) -> Result<(), ExtractionError> {
        let reader = self
            .reader
            .as_ref()
            .ok_or_else(|| ExtractionError::VideoDecodeFailed {
                detail: "视频读取器已关闭".to_string(),
            })?;
        let position_100ns = (time_sec.max(0.0) * 1e7).round().max(0.0) as u64;
        let position = make_time_propvariant(position_100ns);
        // SAFETY: GUID_NULL with a VT_UI8 100 ns position seeks in stream time.
        unsafe { reader.SetCurrentPosition(&GUID::from_u128(0), &position) }.map_err(|error| {
            ExtractionError::VideoDecodeFailed {
                detail: format!("视频跳转到 {time_sec:.2} 秒失败：{error}"),
            }
        })
    }

    fn read_frame(&mut self) -> Result<Option<RawFrame>, ExtractionError> {
        loop {
            let mut flags: u32 = 0;
            let mut timestamp: i64 = 0;
            let mut sample: Option<IMFSample> = None;
            {
                let reader =
                    self.reader
                        .as_ref()
                        .ok_or_else(|| ExtractionError::VideoDecodeFailed {
                            detail: "视频读取器已关闭".to_string(),
                        })?;
                // SAFETY: ReadSample writes flags/timestamp/sample output pointers.
                unsafe {
                    reader.ReadSample(
                        VIDEO_STREAM,
                        0,
                        None,
                        Some(&mut flags),
                        Some(&mut timestamp),
                        Some(&mut sample),
                    )
                }
                .map_err(|error| ExtractionError::VideoDecodeFailed {
                    detail: format!("读取视频帧失败：{error}"),
                })?;
            }
            if flags & (MF_SOURCE_READERF_ERROR.0 as u32) != 0 {
                return Err(ExtractionError::VideoDecodeFailed {
                    detail: "Media Foundation 报告视频流解码失败".to_string(),
                });
            }
            if flags & (MF_SOURCE_READERF_CURRENTMEDIATYPECHANGED.0 as u32) != 0 {
                self.refresh_stride();
                if sample.is_none() {
                    continue;
                }
            }
            if flags & (MF_SOURCE_READERF_ENDOFSTREAM.0 as u32) != 0 && sample.is_none() {
                return Ok(None);
            }
            let Some(sample) = sample else {
                continue;
            };
            let rgb = self.sample_to_rgb(&sample)?;
            let timestamp_sec = (timestamp.max(0) as f64) / 1e7;
            return Ok(Some(RawFrame::new(
                timestamp_sec,
                self.metadata.width,
                self.metadata.height,
                rgb,
            )));
        }
    }
}

impl Drop for WmfVideoReader {
    fn drop(&mut self) {
        // Release the COM source reader before MFShutdown/CoUninitialize guards
        // (fields drop after this method body).
        if let Some(reader) = self.reader.take() {
            drop(reader);
        }
    }
}

/// Convenience metadata probe used by acceptance tooling and diagnostics.
pub fn probe_video(path: &Path) -> Result<VideoMetadata, ExtractionError> {
    WmfVideoReader::open(path).map(|reader| reader.metadata)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_video_path_reports_chinese_open_error() {
        let directory = tempfile::tempdir().unwrap();
        let missing = directory.path().join("does-not-exist.mp4");
        let error = match WmfVideoReader::open(&missing) {
            Ok(_) => panic!("expected missing file error"),
            Err(error) => error,
        };
        assert_eq!(error.code(), "EXTRACT_VIDEO_OPEN");
        assert!(error.message_zh().contains("视频"));
    }

    #[test]
    fn corrupt_video_reports_chinese_decode_or_format_guidance() {
        let directory = tempfile::tempdir().unwrap();
        let broken = directory.path().join("broken.mp4");
        std::fs::write(&broken, b"this is definitely not an mp4 container").unwrap();
        let error = match WmfVideoReader::open(&broken) {
            Ok(_) => {
                // Some systems may open the handle; decode must then fail.
                let mut reader = WmfVideoReader::open(&broken).unwrap();
                match reader.read_frame() {
                    Ok(_) => panic!("corrupt file unexpectedly decoded"),
                    Err(error) => error,
                }
            }
            Err(error) => error,
        };
        let message = error.message_zh();
        assert!(
            message.contains("视频") && (message.contains("解码") || message.contains("编码")),
            "{message}"
        );
        let hint = error.guidance_zh();
        assert!(
            hint.contains("H.264") || hint.contains("损坏") || hint.contains("完整"),
            "{hint}"
        );
    }
}
