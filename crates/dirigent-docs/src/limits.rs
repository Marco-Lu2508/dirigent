//! Size, count and time limits of document preview (ADR 0004, design D4 and D5).

use std::time::Duration;

/// Largest input document in bytes (50 MB). Checked before any parsing.
pub const MAX_INPUT: u64 = 50 * 1024 * 1024;
/// Largest preview text in bytes (256 MB).
pub const MAX_OUTPUT: usize = 256 * 1024 * 1024;
/// Most entries an OOXML archive may hold.
pub const MAX_ENTRIES: usize = 1000;
/// Largest uncompressed size of one XML part that is read.
pub const MAX_PART: u64 = 64 * 1024 * 1024;
/// Largest declared uncompressed total over all entries of one archive.
pub const MAX_TOTAL: u64 = 256 * 1024 * 1024;
/// Largest declared ratio of uncompressed to compressed size of one entry (checked above 1 MiB).
pub const MAX_RATIO: u64 = 200;
/// Deepest XML element nesting that is accepted.
pub const MAX_DEPTH: usize = 64;
/// Most PDF pages handed to the text extractor, and the highest page that can be rendered.
pub const MAX_PAGES: u32 = 200;
/// Longest time an external converter may run before it is killed.
pub const TIMEOUT: Duration = Duration::from_secs(20);
