//! The sandbox gate (P5 decision D2): computer use runs only inside the Docker sandbox image, never on a host.

use std::path::Path;
use std::sync::Arc;

use crate::error::DesktopError;

/// The environment variable the sandbox image sets to `1`.
pub const SANDBOX_ENV: &str = "DIRIGENT_SANDBOX";
/// The marker file Docker creates in every container.
pub const DOCKERENV: &str = "/.dockerenv";

/// True only when `DIRIGENT_SANDBOX` is exactly `1` AND `/.dockerenv` exists. Both lookups are injected, so the
/// decision is pure and testable.
#[must_use]
pub fn is_sandboxed(env: &dyn Fn(&str) -> Option<String>, exists: &dyn Fn(&Path) -> bool) -> bool {
    env(SANDBOX_ENV).as_deref() == Some("1") && exists(Path::new(DOCKERENV))
}

/// Shared form of the environment lookup of a [`Gate`].
pub type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;
/// Shared form of the file existence check of a [`Gate`].
pub type ExistsFn = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// The gate with its two lookups. [`Gate::real`] reads the process environment and the file system.
#[derive(Clone)]
pub struct Gate {
    env: EnvFn,
    exists: ExistsFn,
}

impl Gate {
    /// A gate with injected lookups (tests).
    #[must_use]
    pub fn new(env: EnvFn, exists: ExistsFn) -> Self {
        Self { env, exists }
    }

    /// The gate of the running process.
    #[must_use]
    pub fn real() -> Self {
        Self::new(Arc::new(|name| std::env::var(name).ok()), Arc::new(Path::exists))
    }

    /// Whether the process is inside the sandbox.
    #[must_use]
    pub fn is_sandboxed(&self) -> bool {
        is_sandboxed(&*self.env, &*self.exists)
    }

    /// The whole gate: the sandbox first (a host never gets past it, whatever the settings say), then the setting.
    ///
    /// # Errors
    /// [`DesktopError::NotSandboxed`] or [`DesktopError::Disabled`].
    pub fn check(&self, enabled: bool) -> Result<(), DesktopError> {
        if !self.is_sandboxed() {
            return Err(DesktopError::NotSandboxed);
        }
        if !enabled {
            return Err(DesktopError::Disabled);
        }
        Ok(())
    }
}
