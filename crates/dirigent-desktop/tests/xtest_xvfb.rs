//! P-DESK1 acceptance: the real XTEST sink against a real Xvfb started by the supervisor. Ignored by default; it needs
//! an `Xvfb` program on `PATH` and is skipped with a printed reason when none is found. NOT run on the build host.
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::path::Path;
use std::sync::Arc;

use dirigent_desktop::input::Action;
use dirigent_desktop::{DesktopError, FrameSink, Gate, Status, Supervisor, SupervisorConfig, X11Source};
use dirigent_types::{DesktopEvent, DesktopSettings};

/// True when an `Xvfb` binary is on `PATH`.
fn xvfb_on_path() -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join("Xvfb").is_file()))
}

/// Starts the real display through the supervisor, sends a key and a click through the real sink, and stops it.
#[tokio::test]
#[ignore = "needs Xvfb"]
async fn real_xvfb_accepts_a_key_and_a_click() {
    if !xvfb_on_path() {
        eprintln!("skipped: no Xvfb on PATH");
        return;
    }
    let gate = Gate::new(Arc::new(|_: &str| Some("1".to_owned())), Arc::new(|_: &Path| true));
    let sink: Arc<dyn FrameSink> = Arc::new(|_: DesktopEvent| {});
    let supervisor = Supervisor::new(gate, SupervisorConfig::production(), X11Source::factory(), sink);
    let settings = DesktopSettings { enabled: true, fps: 5, quality: 60 };
    let started: Result<Status, DesktopError> = supervisor.start(&settings, 320, 240).await;
    assert!(started.is_ok(), "the display must start: {started:?}");
    let key = supervisor.send_input(Action::Key { keysym: 0x61, down: true }).await;
    let key_up = supervisor.send_input(Action::Key { keysym: 0x61, down: false }).await;
    let click = supervisor.send_input(Action::Button { button: 1, down: true }).await;
    let click_up = supervisor.send_input(Action::Button { button: 1, down: false }).await;
    supervisor.stop().await;
    assert!(
        key.is_ok() && key_up.is_ok() && click.is_ok() && click_up.is_ok(),
        "{key:?} {key_up:?} {click:?} {click_up:?}"
    );
}
