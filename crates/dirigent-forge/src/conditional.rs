//! Conditional GET of the forge client (PI12). The validators of one answer (`ETag`, `Last-Modified`) are stored by the
//! caller and sent back as `If-None-Match` and `If-Modified-Since`. A `304` is a normal answer: [`Conditional::NotModified`],
//! never an error, and its body is not read.

use reqwest::header::{ETAG, HeaderMap, LAST_MODIFIED};

/// Validators of one forge answer: the `ETag` and the `Last-Modified` header, when the forge sent them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Validators {
    /// The `ETag` value as sent, quotes included.
    pub etag: Option<String>,
    /// The `Last-Modified` value as sent.
    pub last_modified: Option<String>,
}

impl Validators {
    /// Reads both validators from the headers of an answer. A header that is not valid text is ignored.
    #[must_use]
    pub fn from_headers(headers: &HeaderMap) -> Self {
        let read = |name| headers.get(name).and_then(|value| value.to_str().ok()).map(str::to_owned);
        Self { etag: read(ETAG), last_modified: read(LAST_MODIFIED) }
    }
}

/// The answer of one poll of a list: unchanged since the stored validators, or the first page and its new validators.
#[derive(Debug, PartialEq, Eq)]
pub enum Polled<T> {
    /// The forge answered `304 Not Modified`.
    NotModified,
    /// The forge sent the first page of items, with the validators to store for the next poll.
    Fresh {
        /// The items of the first page, in the forge's order.
        items: Vec<T>,
        /// The validators of this answer.
        validators: Validators,
    },
}

/// The answer of a conditional request.
#[derive(Debug, PartialEq, Eq)]
pub enum Conditional {
    /// The forge sent a body, with the validators to send next time.
    Fresh {
        /// The response body, read up to the client's size cap.
        body: Vec<u8>,
        /// The validators of this answer.
        validators: Validators,
    },
    /// The forge answered `304 Not Modified`: the data is the same as when the validators were issued.
    NotModified,
}
