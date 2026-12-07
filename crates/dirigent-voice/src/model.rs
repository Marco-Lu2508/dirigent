//! Paths of the local model files. A model is named by its catalogue name (`base.en`), never by a path: the name is
//! checked here and joined under the data directory.

use std::path::{Path, PathBuf};

use crate::error::VoiceError;

/// Folder under the data directory that holds the model files.
pub const MODEL_DIR: &str = "voice-models";
/// Longest model name, in bytes; the same bound `dirigent_types` applies to `voice.local_model`.
const NAME_MAX_BYTES: usize = 64;

/// The file a model name stands for: `<data_dir>/voice-models/ggml-<name>.bin`.
///
/// # Errors
/// [`VoiceError::InvalidModel`] when the name is empty, too long, contains a character other than letters, digits,
/// `.`, `-` or `_`, or contains `..`.
pub fn model_path(data_dir: &Path, name: &str) -> Result<PathBuf, VoiceError> {
    if !name_ok(name) {
        return Err(VoiceError::InvalidModel);
    }
    Ok(data_dir.join(MODEL_DIR).join(format!("ggml-{name}.bin")))
}

/// True when the model file of `name` is on disk.
#[must_use]
pub fn model_present(data_dir: &Path, name: &str) -> bool {
    model_path(data_dir, name).is_ok_and(|path| path.is_file())
}

fn name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= NAME_MAX_BYTES
        && name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !name.contains("..")
}
