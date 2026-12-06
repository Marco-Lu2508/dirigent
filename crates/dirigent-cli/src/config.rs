//! Client configuration: server URL and token, from flags, environment and the token file (D10).
//!
//! Precedence: the URL comes from `--url`, then `DIRIGENT_URL`. The token comes from `DIRIGENT_TOKEN`, then
//! `--token-file`. A token is never a command-line argument.

use std::path::PathBuf;

use url::Url;

use crate::token::{CliToken, TokenError, read_token_file};

/// Resolved client configuration.
#[derive(Debug)]
pub struct Config {
    /// Server base URL.
    pub url: Url,
    /// Access token; its `Debug` output masks the value.
    pub token: CliToken,
}

/// Raw inputs in precedence order. Injected so tests never read the real environment.
#[derive(Default)]
pub struct Sources {
    /// The `--url` flag.
    pub url_flag: Option<String>,
    /// The `DIRIGENT_URL` variable.
    pub env_url: Option<String>,
    /// The `DIRIGENT_TOKEN` variable.
    pub env_token: Option<CliToken>,
    /// The `--token-file` flag.
    pub token_file: Option<PathBuf>,
}

/// Errors resolving the configuration. Messages never include the token.
#[derive(Debug, thiserror::Error)]
pub enum ConfigError {
    /// Neither `--url` nor `DIRIGENT_URL` is set.
    #[error("no server URL: pass --url or set DIRIGENT_URL")]
    MissingUrl,
    /// The URL does not parse.
    #[error("invalid server URL")]
    InvalidUrl(#[source] url::ParseError),
    /// Neither `DIRIGENT_TOKEN` nor `--token-file` is set.
    #[error(
        "no token: set DIRIGENT_TOKEN or pass --token-file; create a token with `dirigent-server token rotate`"
    )]
    MissingToken,
    /// The token file was refused or could not be read.
    #[error(transparent)]
    Token(#[from] TokenError),
}

/// Resolves the configuration from injected sources.
pub fn resolve(src: Sources) -> Result<Config, ConfigError> {
    let raw_url = src.url_flag.or(src.env_url).ok_or(ConfigError::MissingUrl)?;
    let url = Url::parse(&raw_url).map_err(ConfigError::InvalidUrl)?;
    let token = match (src.env_token, src.token_file) {
        (Some(token), _) => token,
        (None, Some(path)) => read_token_file(&path)?,
        (None, None) => return Err(ConfigError::MissingToken),
    };
    Ok(Config { url, token })
}

/// Resolves the configuration from the `--url` and `--token-file` flags and the process environment.
pub fn from_process(url_flag: Option<String>, token_file: Option<PathBuf>) -> Result<Config, ConfigError> {
    resolve(Sources {
        url_flag,
        env_url: non_empty("DIRIGENT_URL"),
        env_token: non_empty("DIRIGENT_TOKEN").map(CliToken::new),
        token_file,
    })
}

fn non_empty(key: &str) -> Option<String> {
    std::env::var(key).ok().filter(|value| !value.is_empty())
}
