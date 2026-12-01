//! Frame observer on the ACP byte streams (test seam, HM-H9). Compiled only with the `test-seams` feature.
//!
//! Wraps the agent's output (`reader`) and input (`writer`). Every complete newline-terminated frame is reported with
//! its direction and its text, in the order the bytes crossed the stream. A partial line is buffered until its `\n`
//! arrives. The observer never changes the bytes that flow through.

use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};

use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// Which way a frame travelled, from Dirigent's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Written by Dirigent to the agent.
    Outgoing,
    /// Read by Dirigent from the agent.
    Incoming,
}

/// One complete frame: its direction and its text without the trailing newline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    /// Which way it travelled.
    pub direction: Direction,
    /// The frame text, lossily decoded as UTF-8.
    pub text: String,
}

/// Receives frames in order. Shared between the reader and writer halves.
pub type Observer = Arc<Mutex<Vec<Frame>>>;

static GLOBAL: Mutex<Option<Observer>> = Mutex::new(None);

/// Installs (or clears) a process-wide observer used by every session that has no observer of its own. The contract
/// suite uses it because the driver builds the session configuration itself.
pub fn set_global_observer(observer: Option<Observer>) {
    if let Ok(mut slot) = GLOBAL.lock() {
        *slot = observer;
    }
}

/// The process-wide observer, if one is installed.
#[must_use]
pub fn global_observer() -> Option<Observer> {
    GLOBAL.lock().ok().and_then(|slot| slot.clone())
}

/// Splits a byte stream into newline-terminated frames and appends each to the observer.
#[derive(Debug, Default)]
struct LineSplitter {
    pending: Vec<u8>,
}

impl LineSplitter {
    fn feed(&mut self, direction: Direction, bytes: &[u8], observer: &Observer) {
        for &byte in bytes {
            if byte == b'\n' {
                let text = String::from_utf8_lossy(&self.pending).into_owned();
                self.pending.clear();
                if let Ok(mut frames) = observer.lock() {
                    frames.push(Frame { direction, text });
                }
            } else {
                self.pending.push(byte);
            }
        }
    }
}

/// An `AsyncRead` that reports the incoming frames it yields.
pub struct TapRead<R> {
    inner: Pin<Box<R>>,
    splitter: LineSplitter,
    observer: Observer,
}

impl<R: AsyncRead> TapRead<R> {
    /// Wraps `inner`; frames read through it are reported to `observer` as [`Direction::Incoming`].
    pub fn new(inner: R, observer: Observer) -> Self {
        Self { inner: Box::pin(inner), splitter: LineSplitter::default(), observer }
    }
}

impl<R: AsyncRead> AsyncRead for TapRead<R> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        let before = buf.filled().len();
        let polled = self.inner.as_mut().poll_read(cx, buf);
        if let Poll::Ready(Ok(())) = polled {
            let observer = self.observer.clone();
            let bytes = buf.filled()[before..].to_vec();
            self.splitter.feed(Direction::Incoming, &bytes, &observer);
        }
        polled
    }
}

/// An `AsyncWrite` that reports the outgoing frames it accepts.
pub struct TapWrite<W> {
    inner: Pin<Box<W>>,
    splitter: LineSplitter,
    observer: Observer,
}

impl<W: AsyncWrite> TapWrite<W> {
    /// Wraps `inner`; frames written through it are reported to `observer` as [`Direction::Outgoing`].
    pub fn new(inner: W, observer: Observer) -> Self {
        Self { inner: Box::pin(inner), splitter: LineSplitter::default(), observer }
    }
}

impl<W: AsyncWrite> AsyncWrite for TapWrite<W> {
    fn poll_write(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        let polled = self.inner.as_mut().poll_write(cx, buf);
        if let Poll::Ready(Ok(written)) = polled {
            let observer = self.observer.clone();
            self.splitter.feed(Direction::Outgoing, &buf[..written], &observer);
        }
        polled
    }

    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.inner.as_mut().poll_flush(cx)
    }

    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        self.inner.as_mut().poll_shutdown(cx)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used)]

    use super::*;
    use tokio::io::AsyncReadExt;

    fn new_observer() -> Observer {
        Arc::new(Mutex::new(Vec::new()))
    }

    #[tokio::test]
    async fn reports_a_request_and_its_response_in_order() {
        let observer = new_observer();
        let request = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\"}\n";
        let response = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n";
        let mut writer = TapWrite::new(tokio::io::sink(), observer.clone());
        tokio::io::AsyncWriteExt::write_all(&mut writer, request).await.unwrap();
        let mut reader = TapRead::new(&response[..], observer.clone());
        let mut sink = Vec::new();
        reader.read_to_end(&mut sink).await.unwrap();

        let frames = observer.lock().unwrap().clone();
        assert_eq!(frames.len(), 2, "one request and one response");
        assert_eq!(frames[0].direction, Direction::Outgoing);
        assert!(frames[0].text.contains("\"method\":\"initialize\""));
        assert_eq!(frames[1].direction, Direction::Incoming);
        assert!(frames[1].text.contains("\"result\""));
    }

    #[tokio::test]
    async fn buffers_a_partial_line_until_its_newline() {
        let observer = new_observer();
        let mut writer = TapWrite::new(tokio::io::sink(), observer.clone());
        tokio::io::AsyncWriteExt::write_all(&mut writer, b"{\"a\":").await.unwrap();
        assert!(observer.lock().unwrap().is_empty(), "no frame before its newline");
        tokio::io::AsyncWriteExt::write_all(&mut writer, b"1}\n").await.unwrap();
        let frames = observer.lock().unwrap().clone();
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0].text, "{\"a\":1}");
    }

    #[tokio::test]
    async fn passes_the_bytes_through_unchanged() {
        let observer = new_observer();
        let payload = b"line one\nline two\n";
        let mut reader = TapRead::new(&payload[..], observer.clone());
        let mut out = Vec::new();
        reader.read_to_end(&mut out).await.unwrap();
        assert_eq!(out, payload, "the observer never alters the stream");
        assert_eq!(observer.lock().unwrap().len(), 2);
    }
}
