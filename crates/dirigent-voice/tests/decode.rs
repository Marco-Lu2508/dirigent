//! Decoder tests of PFM3: WAV is decoded and resampled, `WebM` is refused as Unsupported, and truncated input is refused
//! without a panic. The sine fixture is generated here; no recorded voice is committed.
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]

use dirigent_voice::decode::{MODEL_RATE, decode_wav, to_mono_16k};
use dirigent_voice::{AudioInput, AudioMime, VoiceError};

/// A mono 16-bit PCM WAV of a sine tone, built by hand.
fn sine_wav(rate: u32, seconds: f32, freq: f32) -> Vec<u8> {
    let frames = (rate as f32 * seconds) as usize;
    let mut data = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f32 / rate as f32;
        let sample = (t * freq * std::f32::consts::TAU).sin() * 0.5;
        data.extend_from_slice(&((sample * 32_767.0) as i16).to_le_bytes());
    }
    let mut out = Vec::new();
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&((36 + data.len()) as u32).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16_u32.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * 2).to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&16_u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    out.extend_from_slice(&data);
    out
}

#[test]
fn wav_is_decoded_and_resampled_to_16k_mono() {
    let wav = sine_wav(8_000, 0.5, 440.0);
    let pcm = decode_wav(&wav).expect("decode");
    assert_eq!(pcm.sample_rate, 8_000);
    assert_eq!(pcm.samples.len(), 4_000);
    let mono = to_mono_16k(&AudioInput { mime: AudioMime::Wav, bytes: wav }).expect("to 16k");
    assert_eq!(mono.len(), MODEL_RATE as usize / 2);
    let peak = mono.iter().fold(0.0_f32, |acc, s| acc.max(s.abs()));
    assert!((peak - 0.5).abs() < 0.02, "peak {peak}");
}

#[test]
fn webm_is_unsupported_with_a_marker() {
    let input = AudioInput { mime: AudioMime::Webm, bytes: b"\x1aE\xdf\xa3 not decoded here".to_vec() };
    assert!(matches!(to_mono_16k(&input), Err(VoiceError::Unsupported(_))));
}

#[test]
fn truncated_wav_is_refused_without_panic() {
    let wav = sine_wav(8_000, 0.1, 220.0);
    for cut in [0, 4, 11, 12, 20, 36, 44, wav.len() - 1] {
        let result = decode_wav(&wav[..cut]);
        assert!(result.is_err(), "cut at {cut} must be refused");
    }
}

#[test]
fn chunk_larger_than_file_is_refused() {
    let mut wav = sine_wav(8_000, 0.1, 220.0);
    // The data chunk size is at byte 40; claim more bytes than the file has.
    wav[40..44].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(matches!(decode_wav(&wav), Err(VoiceError::Decode(_))));
}
