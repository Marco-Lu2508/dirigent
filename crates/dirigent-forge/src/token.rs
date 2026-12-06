//! The forge token. It is a secret: `Debug` prints a fixed marker, there is no `Display` and no serialisation, and the
//! value leaves the type only through the crate-private [`ForgeToken::expose`] used by the header builder.

use std::fmt;

use zeroize::Zeroizing;

/// Number of trailing characters the UI hint shows.
const HINT_TAIL: usize = 4;
/// Shortest token that gets a hint with its tail; shorter tokens show only the ellipsis.
const HINT_MIN_LEN: usize = 8;

/// A forge access token. The value is wiped from memory when the token is dropped.
pub struct ForgeToken(Zeroizing<String>);

impl ForgeToken {
    /// The token value for the `Authorization` header. Crate-private: the value never leaves the forge clients.
    #[allow(dead_code)] // used by the client header builder from PI2 on
    pub(crate) fn expose(&self) -> &str {
        self.0.as_str()
    }

    /// A display hint for the UI: `…` followed by the last four characters, or `…` alone when the token has fewer than
    /// eight characters. The hint is the only part of a token that may be shown.
    #[must_use]
    pub fn hint(&self) -> String {
        let chars: Vec<char> = self.0.chars().collect();
        if chars.len() < HINT_MIN_LEN {
            return "…".to_owned();
        }
        let tail: String = chars[chars.len() - HINT_TAIL..].iter().collect();
        format!("…{tail}")
    }
}

impl From<&str> for ForgeToken {
    fn from(value: &str) -> Self {
        Self(Zeroizing::new(value.to_owned()))
    }
}

impl From<String> for ForgeToken {
    fn from(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
}

impl fmt::Debug for ForgeToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ForgeToken(***)")
    }
}
