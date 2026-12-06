//! PCM conversion and in-memory WAV encoding.
//!
//! The sherpa-onnx model used by the MVP emits mono `f32` samples at 8 kHz.
//! Bevy/rodio ultimately adapts to the real output device, but the app first
//! normalises every clip to 48 kHz stereo 16-bit WAV:
//!
//! - a linear resampler handles the common 8 kHz / 22.05 kHz model rates;
//! - mono is duplicated into the two output channels;
//! - a short fade avoids clicks at sentence boundaries;
//! - the output `Vec<u8>` is encoded once and then cached, so replaying a
//!   fixed narration line does not allocate or convert again.

/// Sample rate used for the WAV handed to Bevy.
pub const OUTPUT_SAMPLE_RATE: u32 = 48_000;
/// Interleaved channel count used for the WAV handed to Bevy.
pub const OUTPUT_CHANNELS: u16 = 2;
/// Fade length at both ends of a clip, in seconds (avoids speaker clicks).
const FADE_SECONDS: f32 = 0.008;
/// Size of the canonical 44-byte PCM WAV header.
const WAV_HEADER_BYTES: usize = 44;

/// Linearly resamples mono `f32` samples.
///
/// `to == from` and zero-length inputs are returned as a copy / empty buffer.
/// Values outside `-1.0..=1.0` are deliberately left for the encoder to clip.
pub fn resample_linear(samples: &[f32], from_rate: u32, to_rate: u32) -> Vec<f32> {
    if samples.is_empty() || from_rate == 0 || to_rate == 0 || from_rate == to_rate {
        return samples.to_vec();
    }

    let ratio = to_rate as f64 / from_rate as f64;
    let output_len = ((samples.len() as f64) * ratio).round().max(1.0) as usize;
    let mut output = Vec::with_capacity(output_len);
    let last = samples.len() - 1;

    for index in 0..output_len {
        let source_position = index as f64 / ratio;
        let left = source_position.floor() as usize;
        let fraction = (source_position - left as f64) as f32;
        let left_sample = samples[left.min(last)];
        let right_sample = samples[(left + 1).min(last)];
        output.push(left_sample + (right_sample - left_sample) * fraction);
    }
    output
}

/// Applies a short linear fade-in/fade-out in place.
pub fn apply_fade(samples: &mut [f32], sample_rate: u32) {
    if samples.is_empty() || sample_rate == 0 {
        return;
    }
    let fade_len = ((sample_rate as f32 * FADE_SECONDS) as usize).min(samples.len() / 2);
    if fade_len == 0 {
        return;
    }
    for index in 0..fade_len {
        let gain = index as f32 / fade_len as f32;
        samples[index] *= gain;
        let tail = samples.len() - 1 - index;
        samples[tail] *= gain;
    }
}

/// Duplicates a mono buffer into interleaved stereo.
pub fn mono_to_stereo(samples: &[f32]) -> Vec<f32> {
    let mut output = Vec::with_capacity(samples.len().saturating_mul(2));
    for sample in samples {
        output.push(*sample);
        output.push(*sample);
    }
    output
}

/// Encodes interleaved `f32` samples as a 16-bit PCM WAV byte buffer.
pub fn encode_wav(samples: &[f32], sample_rate: u32, channels: u16) -> Vec<u8> {
    let channels = channels.max(1);
    let bits_per_sample = 16u16;
    let block_align = channels * bits_per_sample / 8;
    let byte_rate = sample_rate * u32::from(block_align);
    let data_len = samples.len().saturating_mul(2);
    let riff_len = (36 + data_len).min(u32::MAX as usize) as u32;

    let mut output = Vec::with_capacity(WAV_HEADER_BYTES + data_len);
    output.extend_from_slice(b"RIFF");
    output.extend_from_slice(&riff_len.to_le_bytes());
    output.extend_from_slice(b"WAVE");
    output.extend_from_slice(b"fmt ");
    output.extend_from_slice(&16u32.to_le_bytes());
    output.extend_from_slice(&1u16.to_le_bytes()); // PCM
    output.extend_from_slice(&channels.to_le_bytes());
    output.extend_from_slice(&sample_rate.to_le_bytes());
    output.extend_from_slice(&byte_rate.to_le_bytes());
    output.extend_from_slice(&block_align.to_le_bytes());
    output.extend_from_slice(&bits_per_sample.to_le_bytes());
    output.extend_from_slice(b"data");
    output.extend_from_slice(&(data_len as u32).to_le_bytes());

    for sample in samples {
        let value = (sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16;
        output.extend_from_slice(&value.to_le_bytes());
    }
    output
}

/// Converts model output into the exact WAV buffer handed to Bevy.
///
/// Returns the encoded bytes plus the playback duration in seconds. The
/// duration is derived from the normalised 48 kHz buffer, so the app can
/// release the "speaking" state at the right time without polling rodio.
pub fn wav_from_model(samples: &[f32], source_rate: u32) -> (Vec<u8>, f32) {
    let source_rate = source_rate.max(1);
    let mut normalised = resample_linear(samples, source_rate, OUTPUT_SAMPLE_RATE);
    apply_fade(&mut normalised, OUTPUT_SAMPLE_RATE);
    let duration = normalised.len() as f32 / OUTPUT_SAMPLE_RATE as f32;
    let stereo = mono_to_stereo(&normalised);
    (
        encode_wav(&stereo, OUTPUT_SAMPLE_RATE, OUTPUT_CHANNELS),
        duration,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resampling_8k_to_48k_multiplies_the_length_by_six() {
        let samples = vec![0.25f32; 800];
        let output = resample_linear(&samples, 8_000, 48_000);
        assert_eq!(output.len(), 4_800);
        assert!(output.iter().all(|sample| (*sample - 0.25).abs() < 1e-6));
    }

    #[test]
    fn resampling_keeps_the_endpoints_and_interpolates_between() {
        let output = resample_linear(&[0.0, 1.0], 2, 4);
        assert_eq!(output.len(), 4);
        assert!((output[0] - 0.0).abs() < 1e-6);
        assert!((output[1] - 0.5).abs() < 1e-6);
        assert!((output[2] - 1.0).abs() < 1e-6);
        assert!((output[3] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn same_rate_is_a_copy_and_empty_input_stays_empty() {
        let samples = vec![0.1, -0.2, 0.3];
        assert_eq!(resample_linear(&samples, 22_050, 22_050), samples);
        assert!(resample_linear(&[], 8_000, 48_000).is_empty());
    }

    #[test]
    fn stereo_is_interleaved_and_duplicated() {
        assert_eq!(mono_to_stereo(&[0.1, 0.2]), vec![0.1, 0.1, 0.2, 0.2]);
    }

    #[test]
    fn wav_header_describes_16_bit_stereo_pcm() {
        let samples = vec![0.0f32; 960];
        let wav = encode_wav(&samples, 48_000, 2);
        assert_eq!(&wav[0..4], b"RIFF");
        assert_eq!(&wav[8..12], b"WAVE");
        assert_eq!(&wav[12..16], b"fmt ");
        assert_eq!(u16::from_le_bytes([wav[20], wav[21]]), 1);
        assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 2);
        assert_eq!(
            u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
            48_000
        );
        assert_eq!(&wav[36..40], b"data");
        assert_eq!(
            u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize,
            samples.len() * 2
        );
        assert_eq!(wav.len(), WAV_HEADER_BYTES + samples.len() * 2);
    }

    #[test]
    fn samples_are_clipped_instead_of_wrapping() {
        let wav = encode_wav(&[2.0, -2.0], 48_000, 1);
        let first = i16::from_le_bytes([wav[44], wav[45]]);
        let second = i16::from_le_bytes([wav[46], wav[47]]);
        assert_eq!(first, i16::MAX);
        assert_eq!(second, -i16::MAX);
    }

    #[test]
    fn model_pcm_becomes_a_48k_stereo_wav_with_matching_duration() {
        let samples = vec![0.1f32; 8_000]; // one second at 8 kHz
        let (wav, duration) = wav_from_model(&samples, 8_000);
        assert!((duration - 1.0).abs() < 0.01);
        assert_eq!(
            u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
            OUTPUT_SAMPLE_RATE
        );
        assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), OUTPUT_CHANNELS);
        let data_len = u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]) as usize;
        assert_eq!(data_len, 48_000 * 2 * 2);
    }

    #[test]
    fn fade_does_not_change_the_length_and_starts_silent() {
        let mut samples = vec![1.0f32; 4_800];
        apply_fade(&mut samples, 48_000);
        assert_eq!(samples.len(), 4_800);
        assert_eq!(samples[0], 0.0);
        assert_eq!(samples[4_799], 0.0);
        assert_eq!(samples[2_400], 1.0);
    }
}
