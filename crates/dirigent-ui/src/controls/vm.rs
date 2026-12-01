//! The controls bar's view model: pickers in display order, and filtering of long choice lists. Pure, tested natively.

use dirigent_types::{
    ControlChoice, ControlKind, ControlOption, ControlSource, ControlValue, SessionControls, SessionState,
};

use super::pending::PendingPicks;

/// Selects with more choices than this become a searchable list.
pub const SEARCH_THRESHOLD: usize = 12;

/// One picker of the bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerVm {
    /// Control id, sent back in `SetControl`.
    pub id: String,
    /// Label.
    pub name: String,
    /// Where the picker is placed.
    pub kind: ControlKind,
    /// The widget and the value it shows.
    pub widget: Widget,
    /// Shown in the toolbar rather than under "More".
    pub in_toolbar: bool,
    /// The user can change it now.
    pub interactive: bool,
    /// The shown value is a pick the agent has not confirmed yet.
    pub pending: bool,
    /// Help text.
    pub description: Option<String>,
}

/// How a picker is drawn, with the value it shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Widget {
    /// A choice among `choices`; `value` is the selected choice's value.
    Select {
        /// Selected value.
        value: String,
        /// All choices, in agent order.
        choices: Vec<ControlChoice>,
        /// More than [`SEARCH_THRESHOLD`] choices: draw a search box and a list.
        searchable: bool,
    },
    /// An on/off switch.
    Switch {
        /// Current state.
        on: bool,
    },
}

/// One row of a choice list: a choice, or a group heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChoiceVm {
    /// Value sent on pick; empty for a heading.
    pub value: String,
    /// Label, or the group name for a heading.
    pub name: String,
    /// Help text.
    pub description: Option<String>,
    /// Group the choice belongs to.
    pub group: Option<String>,
    /// True for a group heading row.
    pub header: bool,
}

/// The controls bar of one session, ordered Model, Reasoning, Mode, Speed, Model setting, Other.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ControlsVm {
    /// Every picker; the toolbar shows those with `in_toolbar`, the rest go under "More".
    pub items: Vec<PickerVm>,
}

impl ControlsVm {
    /// Builds the bar. Empty controls give no pickers. While the session is Starting, Failed or Closed every picker is
    /// read-only. A pending pick replaces the shown value until a snapshot confirms it.
    #[must_use]
    pub fn from(c: &SessionControls, pending: &PendingPicks, state: &SessionState) -> Self {
        let live =
            !matches!(state, SessionState::Starting | SessionState::Failed { .. } | SessionState::Closed);
        let mut items: Vec<PickerVm> = c
            .options
            .iter()
            .map(|option| picker(option, pending.get(&option.id).map(|p| &p.value), live))
            .collect();
        items.sort_by_key(|item| rank(item.kind));
        Self { items }
    }
}

/// Keeps the choices whose name, description or group contains `query` (case-insensitive, trimmed). A group heading
/// row precedes the first kept choice of each group. An empty query keeps everything.
#[must_use]
pub fn filter_choices(choices: &[ControlChoice], query: &str) -> Vec<ChoiceVm> {
    let query = query.trim().to_lowercase();
    let mut out = Vec::new();
    let mut last_group: Option<&str> = None;
    for choice in choices.iter().filter(|c| matches_query(c, &query)) {
        if let Some(group) = choice.group.as_deref()
            && last_group != Some(group)
        {
            out.push(ChoiceVm {
                value: String::new(),
                name: group.to_owned(),
                description: None,
                group: Some(group.to_owned()),
                header: true,
            });
        }
        last_group = choice.group.as_deref();
        out.push(ChoiceVm {
            value: choice.value.clone(),
            name: choice.name.clone(),
            description: choice.description.clone(),
            group: choice.group.clone(),
            header: false,
        });
    }
    out
}

/// Whether a choice matches a lower-case query.
fn matches_query(choice: &ControlChoice, query: &str) -> bool {
    query.is_empty()
        || choice.name.to_lowercase().contains(query)
        || choice.description.as_deref().is_some_and(|d| d.to_lowercase().contains(query))
        || choice.group.as_deref().is_some_and(|g| g.to_lowercase().contains(query))
}

/// Display rank of a kind.
fn rank(kind: ControlKind) -> u8 {
    match kind {
        ControlKind::Model => 0,
        ControlKind::Reasoning => 1,
        ControlKind::Mode => 2,
        ControlKind::Speed => 3,
        ControlKind::ModelSetting => 4,
        ControlKind::Other => 5,
    }
}

/// Whether the toolbar shows this kind directly.
fn shows_in_toolbar(kind: ControlKind) -> bool {
    matches!(kind, ControlKind::Model | ControlKind::Reasoning | ControlKind::Mode | ControlKind::Speed)
}

/// Builds one picker. A pending pick of the same shape replaces the agent's value.
fn picker(option: &ControlOption, pending: Option<&ControlValue>, live: bool) -> PickerVm {
    let widget = match (&option.value, pending) {
        (ControlValue::Toggle(on), pending) => Widget::Switch {
            on: match pending {
                Some(ControlValue::Toggle(shown)) => *shown,
                _ => *on,
            },
        },
        (ControlValue::Select(value), pending) => Widget::Select {
            value: match pending {
                Some(ControlValue::Select(shown)) => shown.clone(),
                _ => value.clone(),
            },
            choices: option.choices.clone(),
            searchable: option.choices.len() > SEARCH_THRESHOLD,
        },
    };
    PickerVm {
        id: option.id.clone(),
        // The spec's toolbar label for the speed control.
        name: if option.kind == ControlKind::Speed { "Fast".to_owned() } else { option.name.clone() },
        kind: option.kind,
        widget,
        in_toolbar: shows_in_toolbar(option.kind),
        interactive: live && option.source != ControlSource::Other,
        pending: pending.is_some(),
        description: option.description.clone(),
    }
}
