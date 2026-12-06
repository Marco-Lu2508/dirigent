//! The access token: a secret type that never prints, and the reader of the token file (D10).

use std::fmt;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

/// Access token for the server. `Debug` prints a mask and there is no `Display`.
pub struct CliToken(Zeroizing<String>);

impl CliToken {
    /// Wraps a token value; the buffer is wiped on drop.
    #[must_use]
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }

    /// Returns the token text for the `Authorization` header only. Never print the result.
    #[must_use]
    pub fn expose(&self) -> &str {
        self.0.as_str()
    }
}

impl fmt::Debug for CliToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("CliToken(***)")
    }
}

/// Errors reading a token file. Messages name the path and never the content.
#[derive(Debug, thiserror::Error)]
pub enum TokenError {
    /// The file could not be opened or read.
    #[error("cannot read token file {}: {source}", .path.display())]
    Read {
        /// The token file.
        path: PathBuf,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The file is readable by its group or by others (Unix only).
    #[error("token file {} is readable by group or others (mode {mode:o}); run `chmod 600` on it", .path.display())]
    Insecure {
        /// The token file.
        path: PathBuf,
        /// The permission bits found on the file.
        mode: u32,
    },
    /// The file holds no token.
    #[error("token file {} is empty", .path.display())]
    Empty {
        /// The token file.
        path: PathBuf,
    },
}

/// Reads a token from `path`. Removes one trailing newline (`\n` or `\r\n`) and keeps all other bytes.
///
/// Refuses the file when its permission bits allow group or other access (Unix), and refuses an empty token.
pub fn read_token_file(path: &Path) -> Result<CliToken, TokenError> {
    let read_err = |source| TokenError::Read { path: path.to_path_buf(), source };
    let mut file = File::open(path).map_err(read_err)?;
    check_mode(&file, path)?;
    let mut text = Zeroizing::new(String::new());
    file.read_to_string(&mut text).map_err(read_err)?;
    let body = text.as_str();
    let body = match body.strip_suffix('\n') {
        Some(stripped) => stripped.strip_suffix('\r').unwrap_or(stripped),
        None => body,
    };
    if body.is_empty() {
        return Err(TokenError::Empty { path: path.to_path_buf() });
    }
    Ok(CliToken::new(body.to_owned()))
}

#[cfg(unix)]
fn check_mode(file: &File, path: &Path) -> Result<(), TokenError> {
    use std::os::unix::fs::PermissionsExt;
    let metadata = file.metadata().map_err(|source| TokenError::Read { path: path.to_path_buf(), source })?;
    let mode = metadata.permissions().mode() & 0o777;
    if mode & 0o077 != 0 {
        return Err(TokenError::Insecure { path: path.to_path_buf(), mode });
    }
    Ok(())
}

#[cfg(not(unix))]
fn check_mode(_file: &File, _path: &Path) -> Result<(), TokenError> {
    // No permission bits to check on this platform; the operator protects the file by other means.
    Ok(())
}
