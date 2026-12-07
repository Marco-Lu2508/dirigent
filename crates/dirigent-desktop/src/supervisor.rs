//! The supervisor: the one owner of the Xvfb child and the capture task. Everything starts behind the gate.

use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use dirigent_types::{DesktopEvent, DesktopSettings};
use rustix::process::{Pid, Signal};
use tokio::process::Child;
use tokio::sync::{Mutex, oneshot};
use tokio::task::{JoinHandle, spawn_blocking};
use tokio::time::{MissedTickBehavior, interval, sleep, timeout};

use crate::capture::{FrameSource, SourceFactory};
use crate::error::DesktopError;
use crate::input::{Action, InputError};
use crate::sandbox::Gate;
use crate::xtest::{InputFactory, SinkCache, X11XTestSink};
use crate::{jpeg, xvfb};

/// Smallest accepted screen side in pixels.
pub const SIZE_MIN: u32 = 64;
/// Largest accepted screen side in pixels.
pub const SIZE_MAX: u32 = 4096;
/// How many times the capture task tries to connect to a display that has just started.
const CONNECT_ATTEMPTS: u32 = 40;
/// Time the child gets to end after `SIGTERM` before it is killed.
const TERM_GRACE: Duration = Duration::from_millis(1500);

/// Where frames and the stop notice go. The server's sink publishes to the event hub; `emit` must not block.
pub trait FrameSink: Send + Sync {
    /// Hands one event over.
    fn emit(&self, event: DesktopEvent);
}

impl<F: Fn(DesktopEvent) + Send + Sync> FrameSink for F {
    fn emit(&self, event: DesktopEvent) {
        self(event);
    }
}

/// Where the supervisor looks for programs and keeps its files.
#[derive(Debug, Clone)]
pub struct SupervisorConfig {
    /// The Xvfb program; a bare name is looked up on `PATH`.
    pub xvfb_program: String,
    /// Directory of the `.X<n>-lock` files.
    pub lock_dir: PathBuf,
    /// Directory of the display sockets.
    pub socket_dir: PathBuf,
}

impl SupervisorConfig {
    /// The standard locations: `Xvfb` on `PATH`, `/tmp` and `/tmp/.X11-unix`.
    #[must_use]
    pub fn production() -> Self {
        Self {
            xvfb_program: "Xvfb".to_owned(),
            lock_dir: PathBuf::from("/tmp"),
            socket_dir: PathBuf::from("/tmp/.X11-unix"),
        }
    }
}

/// What the supervisor reports.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Status {
    /// A desktop runs.
    pub running: bool,
    /// Width in pixels; 0 when none runs.
    pub width: u32,
    /// Height in pixels; 0 when none runs.
    pub height: u32,
}

/// One running desktop.
struct Running {
    child: Child,
    group: Pid,
    display: String,
    lock: PathBuf,
    socket: PathBuf,
    size: (u32, u32),
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

/// Owner of the virtual desktop.
pub struct Supervisor {
    gate: Gate,
    config: SupervisorConfig,
    factory: SourceFactory,
    sink: Arc<dyn FrameSink>,
    input: Arc<SinkCache>,
    slot: Mutex<Option<Running>>,
}

impl Supervisor {
    /// A supervisor with its gate, locations, source factory and sink. The XTEST input opens the real X server.
    #[must_use]
    pub fn new(
        gate: Gate,
        config: SupervisorConfig,
        factory: SourceFactory,
        sink: Arc<dyn FrameSink>,
    ) -> Self {
        let input = Arc::new(SinkCache::new(X11XTestSink::factory()));
        Self { gate, config, factory, sink, input, slot: Mutex::new(None) }
    }

    /// Replaces the XTEST sink factory; the production value is the `x11rb` connection. Test seam.
    #[must_use]
    pub fn with_input(mut self, factory: InputFactory) -> Self {
        self.input = Arc::new(SinkCache::new(factory));
        self
    }

    /// Whether the process is inside the sandbox.
    #[must_use]
    pub fn sandboxed(&self) -> bool {
        self.gate.is_sandboxed()
    }

    /// Sends one input action to the running desktop through its XTEST sink. The sink is opened on first use.
    ///
    /// # Errors
    /// [`InputError::Unsupported`] when no desktop runs or no sink can be opened; otherwise the dispatch error.
    pub async fn send_input(&self, action: Action) -> Result<(), InputError> {
        let display = {
            let mut slot = self.slot.lock().await;
            let run = slot.as_mut().ok_or(InputError::Unsupported)?;
            if !matches!(run.child.try_wait(), Ok(None)) {
                return Err(InputError::Unsupported);
            }
            run.display.clone()
        };
        let input = Arc::clone(&self.input);
        spawn_blocking(move || input.send(&display, &action)).await.map_err(|_| InputError::SinkFailed)?
    }

    /// The state of the desktop. A child that has ended counts as not running.
    pub async fn status(&self) -> Status {
        let mut slot = self.slot.lock().await;
        let Some(run) = slot.as_mut() else { return Status::default() };
        if matches!(run.child.try_wait(), Ok(None)) {
            Status { running: true, width: run.size.0, height: run.size.1 }
        } else {
            Status::default()
        }
    }

    /// Starts the virtual desktop. The gate is checked first: before any process, file or directory is touched.
    ///
    /// # Errors
    /// [`DesktopError::NotSandboxed`] or [`DesktopError::Disabled`] from the gate, then [`DesktopError::BadSize`],
    /// [`DesktopError::AlreadyRunning`] and the errors of the display start.
    pub async fn start(
        &self,
        settings: &DesktopSettings,
        width: u32,
        height: u32,
    ) -> Result<Status, DesktopError> {
        self.gate.check(settings.enabled)?;
        if !(SIZE_MIN..=SIZE_MAX).contains(&width) || !(SIZE_MIN..=SIZE_MAX).contains(&height) {
            return Err(DesktopError::BadSize);
        }
        let mut slot = self.slot.lock().await;
        if let Some(run) = slot.as_mut() {
            if matches!(run.child.try_wait(), Ok(None)) {
                return Err(DesktopError::AlreadyRunning);
            }
            if let Some(old) = slot.take() {
                finish(old).await;
            }
        }
        self.input.clear();
        xvfb::ensure_socket_dir(&self.config.socket_dir)?;
        let display = xvfb::pick_display(&self.config.lock_dir, &self.config.socket_dir)?;
        let display_name = format!(":{display}");
        let mut child = xvfb::spawn(&self.config.xvfb_program, display, width, height).await?;
        let group = child.id().and_then(|pid| i32::try_from(pid).ok()).and_then(Pid::from_raw);
        let lock = xvfb::lock_path(&self.config.lock_dir, display);
        let socket = xvfb::socket_path(&self.config.socket_dir, display);
        let ready = xvfb::wait_ready(&lock, &mut child).await;
        let (Some(group), Ok(())) = (group, ready) else {
            let _ = child.start_kill();
            let _ = child.wait().await;
            let _ = fs::remove_file(&lock);
            return Err(DesktopError::Spawn);
        };
        let (stop, stop_rx) = oneshot::channel();
        let job = CaptureJob {
            display: display_name.clone(),
            factory: Arc::clone(&self.factory),
            sink: Arc::clone(&self.sink),
            fps: settings.fps.clamp(1, 15),
            quality: settings.quality.clamp(1, 100),
        };
        let task = tokio::spawn(job.run(stop_rx));
        let display = display_name;
        *slot = Some(Running { child, group, display, lock, socket, size: (width, height), stop, task });
        Ok(Status { running: true, width, height })
    }

    /// Stops the desktop: ends the capture, kills the child's process group and removes the lock file. Nothing
    /// running is not an error.
    pub async fn stop(&self) {
        self.input.clear();
        let taken = self.slot.lock().await.take();
        if let Some(run) = taken {
            finish(run).await;
            self.sink.emit(DesktopEvent::Stopped { reason: "stopped".to_owned() });
        }
    }
}

/// Ends one desktop: capture task first, then the child's process group, then the files.
async fn finish(mut run: Running) {
    let _ = run.stop.send(());
    if timeout(Duration::from_secs(3), &mut run.task).await.is_err() {
        run.task.abort();
    }
    let _ = rustix::process::kill_process_group(run.group, Signal::TERM);
    if timeout(TERM_GRACE, run.child.wait()).await.is_err() {
        let _ = rustix::process::kill_process_group(run.group, Signal::KILL);
        let _ = run.child.wait().await;
    }
    let _ = fs::remove_file(&run.lock);
    let _ = fs::remove_file(&run.socket);
}

/// Everything the capture task needs.
struct CaptureJob {
    display: String,
    factory: SourceFactory,
    sink: Arc<dyn FrameSink>,
    fps: u8,
    quality: u8,
}

impl CaptureJob {
    /// Connects, then emits one frame per tick until stopped. The tick skips when an encode runs long, so frames
    /// never queue up behind a slow encoder.
    async fn run(self, mut stop: oneshot::Receiver<()>) {
        let Some(mut source) = self.connect(&mut stop).await else { return };
        let mut ticker = interval(Duration::from_millis(1000 / u64::from(self.fps)));
        ticker.set_missed_tick_behavior(MissedTickBehavior::Skip);
        let mut seq = 0_u64;
        loop {
            tokio::select! {
                _ = &mut stop => return,
                _ = ticker.tick() => {}
            }
            let quality = self.quality;
            let Ok((back, result)) = spawn_blocking(move || {
                let result = grab_encoded(source.as_mut(), quality);
                (source, result)
            })
            .await
            else {
                self.fail();
                return;
            };
            source = back;
            let Ok((width, height, bytes)) = result else {
                self.fail();
                return;
            };
            seq += 1;
            self.sink.emit(DesktopEvent::Frame { seq, width, height, jpeg_b64: STANDARD.encode(bytes) });
        }
    }

    /// Opens the frame source, retrying while the display starts. `None` after a stop or a final failure.
    async fn connect(&self, stop: &mut oneshot::Receiver<()>) -> Option<Box<dyn FrameSource>> {
        for _ in 0..CONNECT_ATTEMPTS {
            let (factory, display) = (Arc::clone(&self.factory), self.display.clone());
            if let Ok(Ok(source)) = spawn_blocking(move || factory(&display)).await {
                return Some(source);
            }
            tokio::select! {
                _ = &mut *stop => return None,
                () = sleep(Duration::from_millis(100)) => {}
            }
        }
        self.fail();
        None
    }

    fn fail(&self) {
        self.sink.emit(DesktopEvent::Stopped { reason: DesktopError::Capture.code().to_owned() });
    }
}

/// One blocking capture and JPEG encode.
fn grab_encoded(source: &mut dyn FrameSource, quality: u8) -> Result<(u32, u32, Vec<u8>), DesktopError> {
    let frame = source.grab()?;
    let bytes = jpeg::encode(&frame, quality)?;
    Ok((frame.width, frame.height, bytes))
}
