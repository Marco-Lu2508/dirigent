//! What a pane shows: the existing panel components of the tab shell, mounted as they are (no copies).

use dirigent_types::PanelId;
use leptos::prelude::*;

use crate::app::Ctx;
use crate::files::FilesBrowser;
use crate::git::GitPanel;
use crate::logs::view::LogsPanel;
use crate::panel_projects::ProjectsPanel;
use crate::panel_settings::SettingsPanel;
use crate::sidebar::Sidebar;
use crate::state::AppState;
use crate::terminal::TerminalPanel;

/// The project the Files pane lists: the open session's project, else the first project.
#[must_use]
pub fn files_project(state: &AppState) -> Option<String> {
    let from_session = state
        .open
        .as_ref()
        .and_then(|open| state.sessions.iter().find(|s| &s.id == open))
        .and_then(|s| s.project_id.as_ref())
        .map(|id| id.as_str().to_owned());
    from_session.or_else(|| state.projects.first().map(|p| p.id.as_str().to_owned()))
}

/// The component of `panel`. `Diff` is the Git panel, which holds the diff view.
pub fn panel_content(ctx: Ctx, panel: PanelId) -> AnyView {
    match panel {
        PanelId::Sessions => view! { <Sidebar ctx=ctx /> }.into_any(),
        PanelId::Projects => view! { <ProjectsPanel ctx=ctx /> }.into_any(),
        PanelId::Terminal => view! { <TerminalPanel ctx=ctx /> }.into_any(),
        PanelId::Files => files_view(ctx),
        PanelId::Diff => view! { <GitPanel ctx=ctx /> }.into_any(),
        PanelId::Logs => view! { <LogsPanel ctx=ctx /> }.into_any(),
        PanelId::Settings => view! { <SettingsPanel ctx=ctx /> }.into_any(),
    }
}

/// The files browser of the current project, rebuilt when the project changes.
fn files_view(ctx: Ctx) -> AnyView {
    let project = Memo::new(move |_| ctx.state.with(files_project));
    view! {
        {move || match project.get() {
            Some(root) => view! { <FilesBrowser root=root /> }.into_any(),
            None => view! { <p class="muted">"Add a project to browse its files."</p> }.into_any(),
        }}
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_project_means_no_files_root() {
        assert_eq!(files_project(&AppState::default()), None);
    }
}
