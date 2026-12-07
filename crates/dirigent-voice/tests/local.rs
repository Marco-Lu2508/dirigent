//! Acceptance 6 and the local-model part of 7 of PFM3. The whisper binding is not linked, so transcription itself is
//! not tested here; see docs/features/dictation.md.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use dirigent_types::{VoiceProvider, VoiceSettings};
use dirigent_voice::local::LocalTranscriber;
use dirigent_voice::model::{MODEL_DIR, model_path, model_present};
use dirigent_voice::{AudioInput, AudioMime, Opts, Transcriber, VoiceError, default_provider};

/// Writes a 1 MB dummy model file under `<dir>/voice-models/ggml-base.en.bin`. The test checks selection only.
fn write_dummy_model(dir: &std::path::Path) {
    let folder = dir.join(MODEL_DIR);
    std::fs::create_dir_all(&folder).expect("mkdir");
    std::fs::write(folder.join("ggml-base.en.bin"), vec![0_u8; 1024 * 1024]).expect("write model");
}

// Acceptance 6: with a model present and no key, the local provider is selected.
#[test]
fn local_is_selected_without_key() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_dummy_model(dir.path());
    let settings = VoiceSettings::default();
    let ready = model_present(dir.path(), &settings.local_model);
    assert!(ready, "the dummy model must be found");
    assert_eq!(default_provider(&settings, &[], ready), Ok(VoiceProvider::Local));
}

// Acceptance 7 (normal suite part): with the model file absent, the local provider answers ModelMissing.
#[tokio::test]
async fn missing_model_file_is_model_missing() {
    let dir = tempfile::tempdir().expect("tempdir");
    let transcriber = LocalTranscriber::new(model_path(dir.path(), "base.en").expect("name"));
    let audio = AudioInput { mime: AudioMime::Wav, bytes: Vec::new() };
    let err = transcriber.transcribe(&audio, &Opts::default()).await.expect_err("no model");
    assert_eq!(err, VoiceError::ModelMissing);
}

// Model names are catalogue names, never paths: a traversal name is refused before any path is built.
#[test]
fn model_name_must_be_plain() {
    let dir = tempfile::tempdir().expect("tempdir");
    for name in ["../etc", "a/b", "", "x..y", "base en"] {
        assert_eq!(model_path(dir.path(), name), Err(VoiceError::InvalidModel), "{name}");
    }
    assert!(model_path(dir.path(), "base.en").is_ok());
}
