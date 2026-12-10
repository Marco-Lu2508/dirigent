//! Card view model: one catalog entry as the agents page shows it, the actions it offers and the status filter.
//! Pure logic, tested natively.

use dirigent_types::{
    AgentId, AgentSource, AuthState, Availability, CatalogEntry, JobKind, JobPhase, JobState, JobView, Trust,
    UpdateOffer,
};

/// The status chip on a card, derived from the availability of the agent on this host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chip {
    /// Installed and usable.
    Ready,
    /// Not installed yet.
    NeedsInstall,
    /// Needs a runtime such as Node or uv first.
    NeedsRuntime,
    /// Not supported on this host.
    Unsupported,
    /// Installed but failing its checks.
    Broken,
}

impl Chip {
    /// Text shown in the chip.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Ready => "Ready",
            Self::NeedsInstall => "Not installed",
            Self::NeedsRuntime => "Needs runtime",
            Self::Unsupported => "Unsupported",
            Self::Broken => "Broken",
        }
    }

    fn from_availability(availability: Availability) -> Self {
        match availability {
            Availability::Ready => Self::Ready,
            Availability::NeedsInstall => Self::NeedsInstall,
            Availability::NeedsRuntime => Self::NeedsRuntime,
            Availability::Unsupported => Self::Unsupported,
            Availability::Broken => Self::Broken,
        }
    }
}

/// A running or queued job of one agent, shown as a progress bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Progress {
    /// What the job does.
    pub kind: JobKind,
    /// The step it is on, when known.
    pub phase: Option<JobPhase>,
    /// Bytes done so far.
    pub bytes_done: u64,
    /// Bytes in total, when known.
    pub bytes_total: Option<u64>,
}

impl Progress {
    /// Percent done for the bar, or `None` when the total is unknown or zero.
    #[must_use]
    pub fn percent(&self) -> Option<u8> {
        let total = self.bytes_total.filter(|total| *total > 0)?;
        let pct = self.bytes_done.saturating_mul(100) / total;
        Some(u8::try_from(pct.min(100)).unwrap_or(100))
    }

    fn from_job(job: &JobView) -> Option<Self> {
        matches!(job.state, JobState::Queued | JobState::Running).then(|| Self {
            kind: job.kind,
            phase: job.phase,
            bytes_done: job.bytes_done,
            bytes_total: job.bytes_total,
        })
    }
}

/// One card of the agents page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CardVm {
    /// The agent.
    pub agent_id: AgentId,
    /// Display name.
    pub name: String,
    /// Trust badge.
    pub trust: Trust,
    /// Source badge.
    pub source: AgentSource,
    /// Status chip.
    pub chip: Chip,
    /// Sign-in state.
    pub auth: AuthState,
    /// Whether Dirigent installed and manages the binary (as opposed to a system copy).
    pub managed: bool,
    /// Installed version, if any.
    pub installed_version: Option<String>,
    /// Pinned version, if any.
    pub pinned_version: Option<String>,
    /// Download size of the first install method that reports one.
    pub size_bytes: Option<u64>,
    /// A newer version, when the registry has one.
    pub update: Option<UpdateOffer>,
    /// Text the user must read and echo back before the install runs (community entries).
    pub confirm: Option<String>,
    /// The running or queued job of this agent, if any.
    pub progress: Option<Progress>,
    /// Whether the agent is enabled by the user.
    pub enabled: bool,
    /// Whether the user may edit or remove it; built-ins can only be disabled (`CatalogEntry::editable`).
    pub editable: bool,
}

impl CardVm {
    /// Builds the card of one entry. `job` is the agent's latest job, if any.
    #[must_use]
    pub fn from_entry(entry: &CatalogEntry, job: Option<&JobView>) -> Self {
        let status = &entry.status;
        Self {
            agent_id: entry.info.id.clone(),
            name: entry.spec.name.clone(),
            trust: entry.spec.trust,
            source: entry.spec.source,
            chip: Chip::from_availability(status.availability),
            auth: status.auth,
            managed: status.origin == Some(dirigent_types::LaunchOrigin::Managed),
            installed_version: status.installed_version.clone(),
            pinned_version: status.pinned_version.clone(),
            size_bytes: status.methods.iter().find_map(|method| method.size_bytes),
            update: status.update.clone(),
            confirm: status.methods.iter().find_map(|method| method.confirm.clone()),
            progress: job.and_then(Progress::from_job),
            enabled: entry.state.enabled,
            editable: entry.editable,
        }
    }
}

/// Something the user can do from a card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardAction {
    /// Install the agent.
    Install,
    /// Update to a reviewed version.
    Update,
    /// Update to a version nobody has reviewed; needs a confirmation dialog.
    UpdateUnreviewed,
    /// Pin the installed version.
    Pin,
    /// Uninstall.
    Uninstall,
    /// Check for updates now.
    Check,
    /// Sign in to the agent (CAT-18 wires it; the page hides it until then).
    SignIn,
    /// Remove the agent, or disable it when it is built in; needs a confirmation dialog.
    Remove,
}

impl CardAction {
    /// Button text.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Install => "Install",
            Self::Update | Self::UpdateUnreviewed => "Update",
            Self::Pin => "Pin version",
            Self::Uninstall => "Uninstall",
            Self::Check => "Check for updates",
            Self::SignIn => "Sign in",
            Self::Remove => "Remove",
        }
    }
}

/// The actions a card offers, in display order.
#[must_use]
pub fn actions_for(card: &CardVm) -> Vec<CardAction> {
    let mut actions = Vec::new();
    match card.chip {
        Chip::NeedsInstall => actions.push(CardAction::Install),
        Chip::Ready => {
            if let Some(offer) = &card.update {
                actions.push(if offer.reviewed { CardAction::Update } else { CardAction::UpdateUnreviewed });
            }
            actions.extend([CardAction::Pin, CardAction::Uninstall]);
        }
        Chip::NeedsRuntime | Chip::Unsupported | Chip::Broken => {}
    }
    actions.push(CardAction::Check);
    actions.push(CardAction::Remove);
    if card.auth == AuthState::Unauthenticated {
        actions.push(CardAction::SignIn);
    }
    actions
}

/// Status filter of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum StatusFilter {
    /// Every card.
    #[default]
    All,
    /// Installed and usable.
    Ready,
    /// Not installed yet.
    NotInstalled,
    /// Needs a runtime, unsupported or broken.
    NeedsAttention,
}

impl StatusFilter {
    /// Every filter, in the order the select shows them.
    pub const ALL: [Self; 4] = [Self::All, Self::Ready, Self::NotInstalled, Self::NeedsAttention];

    /// Text of the option.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::All => "All agents",
            Self::Ready => "Ready",
            Self::NotInstalled => "Not installed",
            Self::NeedsAttention => "Needs attention",
        }
    }

    /// Whether a card passes the filter.
    #[must_use]
    pub fn matches(self, card: &CardVm) -> bool {
        match self {
            Self::All => true,
            Self::Ready => card.chip == Chip::Ready,
            Self::NotInstalled => card.chip == Chip::NeedsInstall,
            Self::NeedsAttention => {
                matches!(card.chip, Chip::NeedsRuntime | Chip::Unsupported | Chip::Broken)
            }
        }
    }
}
