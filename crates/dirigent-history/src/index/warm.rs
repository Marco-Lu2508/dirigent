//! Warming a reopened index: the first searches after a restart otherwise pay for page faults on every
//! term dictionary, postings list and fast field they touch.

use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

/// Segment files that searches read: term dictionaries (`term`), postings (`idx`), positions (`pos`), fast
/// fields (`fast`) and field norms (`fieldnorm`). Stored documents (`store`) are only read for the few hits
/// shown, so they are left out.
const SEARCHED: [&str; 5] = ["term", "idx", "pos", "fast", "fieldnorm"];

/// Reads the searched files of the index in `dir` once so the operating system keeps them in its page cache,
/// and returns how many bytes it read. Failures are ignored: warming is an optimisation only.
pub(super) fn touch_files(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    let mut buffer = vec![0_u8; 1 << 20];
    let mut total = 0_u64;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| SEARCHED.contains(&ext)) {
            continue;
        }
        let Ok(mut file) = File::open(&path) else { continue };
        // Reading to a sink would let the library skip the data; filling a buffer and discarding it does not.
        while let Ok(read) = file.read(&mut buffer) {
            if read == 0 {
                break;
            }
            total += read as u64;
            let _ = std::io::sink().write_all(&buffer[..read]);
        }
    }
    total
}
