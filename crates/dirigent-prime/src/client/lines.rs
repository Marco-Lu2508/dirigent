//! Line reader with a hard size cap that is safe to cancel inside `select!`.

use tokio::io::AsyncReadExt;
use tokio::net::unix::OwnedReadHalf;

use super::MAX_LINE_BYTES;

/// Why a line could not be read.
#[derive(Debug)]
pub(crate) enum LineError {
    /// The line exceeded [`MAX_LINE_BYTES`].
    TooLong,
    /// The socket failed.
    Io(std::io::Error),
}

/// Reads `\n`-terminated lines. Memory stays below the cap plus one read chunk.
pub(crate) struct LineReader {
    read: OwnedReadHalf,
    buf: Vec<u8>,
    scanned: usize,
    chunk: Box<[u8]>,
}

impl LineReader {
    pub(crate) fn new(read: OwnedReadHalf) -> Self {
        Self { read, buf: Vec::new(), scanned: 0, chunk: vec![0; 64 * 1024].into_boxed_slice() }
    }

    /// Next line without its terminator, or `None` at end of stream. Cancel-safe: the only await is a socket read
    /// whose bytes are stored before anything else happens.
    pub(crate) async fn next_line(&mut self) -> Result<Option<String>, LineError> {
        loop {
            if let Some(offset) = self.buf[self.scanned..].iter().position(|b| *b == b'\n') {
                let end = self.scanned + offset;
                let mut line: Vec<u8> = self.buf.drain(..=end).collect();
                self.scanned = 0;
                line.pop();
                if line.len() > MAX_LINE_BYTES {
                    return Err(LineError::TooLong);
                }
                return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
            }
            self.scanned = self.buf.len();
            if self.buf.len() > MAX_LINE_BYTES {
                self.buf = Vec::new();
                self.scanned = 0;
                return Err(LineError::TooLong);
            }
            let n = self.read.read(&mut self.chunk).await.map_err(LineError::Io)?;
            if n == 0 {
                return Ok(None);
            }
            self.buf.extend_from_slice(&self.chunk[..n]);
        }
    }
}
