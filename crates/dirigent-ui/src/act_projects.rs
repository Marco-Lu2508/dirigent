//! Project actions: form validation (pure) and the server calls for projects and scripts.

use dirigent_protocol::api::{
    Ack, ProjectAddRequest, ProjectRef, ProjectUpdateRequest, ScriptOutputRequest, ScriptOutputResponse,
    ScriptRef, ScriptRunRef, ScriptSaveRequest,
};
use dirigent_protocol::routes;
use dirigent_types::{AttachmentKind, ProjectId, ProjectInfo, ScriptId, ScriptKind, ScriptRun, ScriptRunId};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::act_attach::upload_text;
use crate::api::{CommandError, post};
use crate::app::Ctx;
use crate::run_view::{Merge, merge_output};
use crate::state::RunOutput;

/// Longest project name the server accepts, in characters.
pub const PROJECT_NAME_MAX: usize = 80;
/// Longest script name the server accepts, in characters.
pub const SCRIPT_NAME_MAX: usize = 60;
/// Longest script command the server accepts, in characters.
pub const SCRIPT_COMMAND_MAX: usize = 8192;

/// Why a form field is invalid. Each variant maps to one message the form shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldError {
    /// The folder path is empty or not absolute.
    PathNotAbsolute,
    /// The name is empty (where required) or longer than the limit.
    NameLength {
        /// The limit in characters.
        max: usize,
    },
    /// The command is empty or longer than the limit.
    CommandLength {
        /// The limit in characters.
        max: usize,
    },
    /// The command contains a NUL byte.
    CommandNul,
}

impl FieldError {
    /// The text the form shows for this error.
    #[must_use]
    pub fn message(self) -> String {
        match self {
            Self::PathNotAbsolute => "Enter an absolute folder path.".to_owned(),
            Self::NameLength { max } => format!("Enter a name of 1 to {max} characters."),
            Self::CommandLength { max } => format!("Enter a command of 1 to {max} characters."),
            Self::CommandNul => "The command cannot contain NUL characters.".to_owned(),
        }
    }
}

/// True for a path the server accepts as a project folder: absolute, with a Unix or Windows drive root.
#[must_use]
pub fn is_absolute_path(path: &str) -> bool {
    let p = path.trim().as_bytes();
    let windows = p.len() >= 3 && p[0].is_ascii_alphabetic() && p[1] == b':' && matches!(p[2], b'\\' | b'/');
    path.trim_start().starts_with('/') || windows
}

/// Checks the add-project form. The name may be empty: the server then uses the folder name.
///
/// # Errors
///
/// Returns the first invalid field.
pub fn validate_project(path: &str, name: &str) -> Result<(), FieldError> {
    if !is_absolute_path(path) {
        return Err(FieldError::PathNotAbsolute);
    }
    if name.chars().count() > PROJECT_NAME_MAX {
        return Err(FieldError::NameLength { max: PROJECT_NAME_MAX });
    }
    Ok(())
}

/// Checks the script form: the name is 1 to 60 characters, the command 1 to 8192 without NUL.
///
/// # Errors
///
/// Returns the first invalid field.
pub fn validate_script(name: &str, command: &str) -> Result<(), FieldError> {
    let name_len = name.chars().count();
    if name_len == 0 || name_len > SCRIPT_NAME_MAX {
        return Err(FieldError::NameLength { max: SCRIPT_NAME_MAX });
    }
    let command_len = command.chars().count();
    if command_len == 0 || command_len > SCRIPT_COMMAND_MAX {
        return Err(FieldError::CommandLength { max: SCRIPT_COMMAND_MAX });
    }
    if command.contains('\0') {
        return Err(FieldError::CommandNul);
    }
    Ok(())
}

/// Whether a project may take a new setup script: at most one per project.
#[must_use]
pub fn can_add_setup(project: &ProjectInfo) -> bool {
    !project.scripts.iter().any(|s| s.kind == ScriptKind::Setup)
}

/// Body of a request that saves a script. `script_id` is `None` for a new script.
#[must_use]
pub fn script_save_body(
    project_id: &ProjectId,
    script_id: Option<ScriptId>,
    kind: ScriptKind,
    name: &str,
    command: &str,
) -> ScriptSaveRequest {
    ScriptSaveRequest {
        project_id: project_id.clone(),
        script_id,
        kind,
        name: name.to_owned(),
        command: command.to_owned(),
    }
}

/// Body of an add-project request; an empty name becomes `None` so the server uses the folder name.
#[must_use]
pub fn project_add_body(path: &str, name: &str) -> ProjectAddRequest {
    let name = name.trim();
    ProjectAddRequest { path: path.trim().to_owned(), name: (!name.is_empty()).then(|| name.to_owned()) }
}

/// Body of an update. `None` keeps a field; an empty string clears it, as the server defines.
#[must_use]
pub fn project_update_body(
    project_id: &ProjectId,
    name: Option<&str>,
    color: Option<&str>,
) -> ProjectUpdateRequest {
    ProjectUpdateRequest {
        project_id: project_id.clone(),
        name: name.map(str::to_owned),
        color: color.map(str::to_owned),
        default_agent: None,
        sort_order: None,
    }
}

/// The CSRF token from the last bootstrap; empty before it.
fn csrf(ctx: Ctx) -> String {
    ctx.csrf.get_untracked()
}

fn report(ctx: Ctx, err: &CommandError) {
    ctx.error.set(Some(err.message.clone()));
}

/// Adds a project folder. The server answers with `GlobalEvent::ProjectUpserted`, which updates the list.
pub fn add_project(ctx: Ctx, path: String, name: String) {
    if let Err(err) = validate_project(&path, &name) {
        ctx.error.set(Some(err.message()));
        return;
    }
    spawn_local(async move {
        let token = csrf(ctx);
        let body = project_add_body(&path, &name);
        if let Err(err) = post::<_, ProjectInfo>(routes::PROJECT_ADD, Some(token.as_str()), &body).await {
            report(ctx, &err);
        }
    });
}

/// Saves a project's name, colour or default agent. `None` keeps a field; an empty string clears it.
pub fn update_project(
    ctx: Ctx,
    project_id: ProjectId,
    name: Option<String>,
    color: Option<String>,
    default_agent: Option<String>,
) {
    spawn_local(async move {
        let token = csrf(ctx);
        let mut body = project_update_body(&project_id, name.as_deref(), color.as_deref());
        body.default_agent = default_agent;
        if let Err(err) = post::<_, ProjectInfo>(routes::PROJECT_UPDATE, Some(token.as_str()), &body).await {
            report(ctx, &err);
        }
    });
}

/// Removes a project. Its sessions and files stay.
pub fn remove_project(ctx: Ctx, project_id: ProjectId) {
    spawn_local(async move {
        let token = csrf(ctx);
        let body = ProjectRef { project_id };
        if let Err(err) = post::<_, Ack>(routes::PROJECT_REMOVE, Some(token.as_str()), &body).await {
            report(ctx, &err);
        }
    });
}

/// Saves a script after validating the form. `script_id` is `None` for a new one.
pub fn save_script(
    ctx: Ctx,
    project_id: ProjectId,
    script_id: Option<ScriptId>,
    kind: ScriptKind,
    name: String,
    command: String,
) {
    if let Err(err) = validate_script(&name, &command) {
        ctx.error.set(Some(err.message()));
        return;
    }
    spawn_local(async move {
        let token = csrf(ctx);
        let body = script_save_body(&project_id, script_id, kind, &name, &command);
        if let Err(err) = post::<_, ProjectInfo>(routes::SCRIPT_SAVE, Some(token.as_str()), &body).await {
            report(ctx, &err);
        }
    });
}

/// Starts a saved script, selects its run and opens its terminal in a read-only tab. Output arrives as `ScriptRunEvent`s.
pub fn run_script(
    ctx: Ctx,
    selected: RwSignal<Option<ScriptRunId>>,
    project_id: ProjectId,
    script_id: ScriptId,
) {
    spawn_local(async move {
        let token = csrf(ctx);
        let body = ScriptRef { project_id, script_id };
        match post::<_, ScriptRun>(routes::SCRIPT_RUN, Some(token.as_str()), &body).await {
            Ok(run) => {
                selected.set(Some(run.id.clone()));
                crate::terminal::script::open_run(ctx, &run);
            }
            Err(err) => report(ctx, &err),
        }
    });
}

/// Uploads the selected output text as a terminal-output attachment and adds it to the composer's attachments. The
/// upload runs in the background; its failure goes to the error banner.
///
/// # Errors
///
/// Reports an error when nothing is selected.
pub fn attach_selection(ctx: Ctx) -> Result<(), String> {
    let text = selected_text().unwrap_or_default();
    if text.trim().is_empty() {
        return Err("Select some output first.".to_owned());
    }
    let csrf = ctx.csrf.get_untracked();
    spawn_local(async move {
        match upload_text(&csrf, "terminal-output.txt", &text, AttachmentKind::TerminalOutput).await {
            Ok(meta) => ctx.state.update(|s| {
                let open = s.open.clone();
                s.drafts.add_attachment(open.as_ref(), meta);
            }),
            Err(message) => ctx.error.set(Some(message)),
        }
    });
    Ok(())
}

/// The text the user has selected on the page, if any.
fn selected_text() -> Option<String> {
    let selection = web_sys::window()?.get_selection().ok()??;
    Some(String::from(selection.to_string()))
}

/// Stops a running script.
pub fn stop_script(ctx: Ctx, run_id: ScriptRunId) {
    spawn_local(async move {
        let token = csrf(ctx);
        let body = ScriptRunRef { run_id };
        if let Err(err) = post::<_, Ack>(routes::SCRIPT_STOP, Some(token.as_str()), &body).await {
            report(ctx, &err);
        }
    });
}

/// Takes every run whose output lost a chunk and fetches it again from the byte offset the UI holds. Clears the
/// pending list first, so a repeated call while a fetch is in flight does not send the same request twice.
pub fn dispatch_refetches(ctx: Ctx) {
    let pending: Vec<(ScriptRunId, u64)> = ctx.state.with_untracked(|s| {
        s.needs_refetch
            .iter()
            .map(|id| (id.clone(), s.run_output.get(id).map_or(0, |o| o.next_offset)))
            .collect()
    });
    if pending.is_empty() {
        return;
    }
    ctx.state.update(|s| s.needs_refetch.clear());
    for (run_id, since) in pending {
        fetch_run_output(ctx, run_id, since);
    }
}

/// Fetches the output of `run_id` from byte `since` and merges it. When the server's buffer starts past bytes the UI
/// never received, the server's buffer replaces the held output: the server's copy is the authoritative one.
fn fetch_run_output(ctx: Ctx, run_id: ScriptRunId, since: u64) {
    spawn_local(async move {
        let token = csrf(ctx);
        let body = ScriptOutputRequest { run_id: run_id.clone(), since };
        match post::<_, ScriptOutputResponse>(routes::SCRIPT_OUTPUT, Some(token.as_str()), &body).await {
            Ok(resp) => ctx.state.update(|s| {
                let output = s.run_output.entry(run_id.clone()).or_default();
                if merge_output(output, resp.offset, &resp.text) == Merge::Gap {
                    let len = u64::try_from(resp.text.len()).unwrap_or(u64::MAX);
                    *output =
                        RunOutput { text: resp.text.clone(), next_offset: resp.offset.saturating_add(len) };
                }
            }),
            Err(err) => report(ctx, &err),
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_path_must_be_absolute() {
        assert_eq!(validate_project("relative/dir", ""), Err(FieldError::PathNotAbsolute));
        assert_eq!(validate_project("", ""), Err(FieldError::PathNotAbsolute));
        assert!(validate_project("/srv/app", "").is_ok());
        assert!(validate_project("C:\\work\\app", "").is_ok());
    }

    #[test]
    fn project_name_is_at_most_80_characters() {
        assert!(validate_project("/srv/app", &"x".repeat(80)).is_ok());
        assert_eq!(validate_project("/srv/app", &"x".repeat(81)), Err(FieldError::NameLength { max: 80 }));
    }

    #[test]
    fn script_name_is_1_to_60_characters() {
        assert_eq!(validate_script("", "make"), Err(FieldError::NameLength { max: 60 }));
        assert!(validate_script(&"n".repeat(60), "make").is_ok());
        assert_eq!(validate_script(&"n".repeat(61), "make"), Err(FieldError::NameLength { max: 60 }));
    }

    #[test]
    fn script_command_is_1_to_8192_characters_without_nul() {
        assert_eq!(validate_script("build", ""), Err(FieldError::CommandLength { max: 8192 }));
        assert!(validate_script("build", &"c".repeat(8192)).is_ok());
        assert_eq!(validate_script("build", &"c".repeat(8193)), Err(FieldError::CommandLength { max: 8192 }));
        assert_eq!(validate_script("build", "make\0"), Err(FieldError::CommandNul));
    }
}
