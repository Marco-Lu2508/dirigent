//! Decoding of recordings to mono samples at the local model's rate (16 kHz). WAV (16-bit PCM and 32-bit float) is
//! decoded here with a small parser. WebM/Opus has no decoder: no pure-Rust decoder with a licence AGENTS.md allows is
//! in the lock file, so `WebM` answers `Unsupported` (ADR 0003 reversal condition). Remote providers get `WebM` unchanged.
//! Tests: `tests/decode.rs`.

use crate::error::VoiceError;
use crate::transcriber::{AudioInput, AudioMime};

/// Sample rate the local model expects.
pub const MODEL_RATE: u32 = 16_000;

/// Decoded audio: interleaved input averaged to mono, samples in `-1.0..=1.0`.
#[derive(Debug, Clone, PartialEq)]
pub struct Pcm {
    /// Rate of `samples`, in hertz.
    pub sample_rate: u32,
    /// Mono samples.
    pub samples: Vec<f32>,
}

/// The sample layout of a WAV `data` chunk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Pcm16,
    Float32,
}

/// The fields of a WAV `fmt ` chunk that decoding needs.
#[derive(Debug, Clone, Copy)]
struct Format {
    channels: u16,
    rate: u32,
    kind: Kind,
}

/// Decodes `audio` to mono samples at [`MODEL_RATE`].
///
/// # Errors
/// `Unsupported` for `WebM`, `Decode` for a malformed WAV.
pub fn to_mono_16k(audio: &AudioInput) -> Result<Vec<f32>, VoiceError> {
    match audio.mime {
        AudioMime::Wav => {
            let pcm = decode_wav(&audio.bytes)?;
            Ok(resample(&pcm, MODEL_RATE))
        }
        AudioMime::Webm => Err(VoiceError::Unsupported("webm/opus decoding is not built in (ADR 0003)")),
    }
}

/// Parses a RIFF/WAVE file. Truncated or inconsistent chunks are refused, never read past their end.
///
/// # Errors
/// [`VoiceError::Decode`] for a malformed file, [`VoiceError::Unsupported`] for a sample format other than 16-bit PCM
/// or 32-bit float.
pub fn decode_wav(bytes: &[u8]) -> Result<Pcm, VoiceError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(VoiceError::Decode("not a RIFF/WAVE file"));
    }
    let mut pos = 12_usize;
    let mut format = None;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let size =
            u32::from_le_bytes([bytes[pos + 4], bytes[pos + 5], bytes[pos + 6], bytes[pos + 7]]) as usize;
        let start = pos + 8;
        let end = start.checked_add(size).ok_or(VoiceError::Decode("chunk size overflows"))?;
        if end > bytes.len() {
            return Err(VoiceError::Decode("truncated chunk"));
        }
        match id {
            b"fmt " => format = Some(parse_fmt(&bytes[start..end])?),
            b"data" => {
                let fmt = format.ok_or(VoiceError::Decode("data chunk before fmt chunk"))?;
                return decode_data(fmt, &bytes[start..end]);
            }
            _ => {}
        }
        pos = end + (size & 1);
    }
    Err(VoiceError::Decode("no data chunk"))
}

/// Reads the `fmt ` chunk body: format tag, channel count, rate and bits per sample.
fn parse_fmt(body: &[u8]) -> Result<Format, VoiceError> {
    if body.len() < 16 {
        return Err(VoiceError::Decode("fmt chunk too short"));
    }
    let tag = u16::from_le_bytes([body[0], body[1]]);
    let channels = u16::from_le_bytes([body[2], body[3]]);
    let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
    let bits = u16::from_le_bytes([body[14], body[15]]);
    if channels == 0 || rate == 0 {
        return Err(VoiceError::Decode("fmt chunk has no channels or rate"));
    }
    let kind = match (tag, bits) {
        (1, 16) => Kind::Pcm16,
        (3, 32) => Kind::Float32,
        _ => return Err(VoiceError::Unsupported("wav sample format (16-bit PCM or 32-bit float only)")),
    };
    Ok(Format { channels, rate, kind })
}

/// Converts the `data` chunk to mono samples. A trailing partial frame is dropped.
fn decode_data(fmt: Format, data: &[u8]) -> Result<Pcm, VoiceError> {
    let width = match fmt.kind {
        Kind::Pcm16 => 2,
        Kind::Float32 => 4,
    };
    let channels = usize::from(fmt.channels);
    let frame = channels * width;
    let mut samples = Vec::with_capacity(data.len() / frame.max(1));
    for chunk in data.chunks_exact(frame) {
        let mut sum = 0.0_f32;
        for sample in chunk.chunks_exact(width) {
            sum += match fmt.kind {
                Kind::Pcm16 => f32::from(i16::from_le_bytes([sample[0], sample[1]])) / 32_768.0,
                Kind::Float32 => {
                    let v = f32::from_le_bytes([sample[0], sample[1], sample[2], sample[3]]);
                    if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 }
                }
            };
        }
        samples.push(sum / f32::from(fmt.channels));
    }
    if samples.is_empty() {
        return Err(VoiceError::Decode("no samples"));
    }
    Ok(Pcm { sample_rate: fmt.rate, samples })
}

/// Linear resampling to `target` hertz. The output is bounded by the input length.
///
/// Positions are integer ratios: output `i` reads input position `i * rate / target`, with the remainder as the
/// interpolation fraction, so no float position drifts over a long recording.
#[must_use]
pub fn resample(pcm: &Pcm, target: u32) -> Vec<f32> {
    if pcm.sample_rate == target || pcm.samples.is_empty() || target == 0 {
        return pcm.samples.clone();
    }
    let last = pcm.samples.len() - 1;
    let rate = u64::from(pcm.sample_rate);
    let step = u64::from(target);
    let out_len = usize::try_from(pcm.samples.len() as u64 * step / rate).unwrap_or(last);
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = u64::try_from(i).unwrap_or(u64::MAX).saturating_mul(rate);
        let idx = usize::try_from(pos / step).unwrap_or(last).min(last);
        let next = (idx + 1).min(last);
        let frac = f32::from(u16::try_from(pos % step * 1024 / step).unwrap_or(0)) / 1024.0;
        let (a, b) = (pcm.samples[idx], pcm.samples[next]);
        out.push(a + (b - a) * frac);
    }
    out
}
