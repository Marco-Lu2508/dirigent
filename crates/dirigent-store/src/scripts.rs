//! Project scripts: saving, deleting, reading and recording runs. Projects themselves live in [`crate::projects`].

use dirigent_types::{ProjectId, ProjectInfo, ProjectScript, ScriptId, ScriptKind};
use rusqlite::{OptionalExtension, params};

use crate::error::StoreError;
use crate::projects::{SCRIPT_COLUMNS, kind_str, load_project, map_constraint, script_from_row};
use crate::store::Store;

/// A script to create or change. `id: None` creates one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptDraft {
    /// The script to change, or `None` to create one.
    pub id: Option<ScriptId>,
    /// Setup or run. A project has at most one setup script.
    pub kind: ScriptKind,
    /// Name, unique within the project.
    pub name: String,
    /// Command line, run with `sh -c` in the project folder.
    pub command: String,
    /// Position in lists.
    pub sort_order: i64,
}

impl Store {
    /// Creates or changes a script of `project` and returns the project with its scripts.
    ///
    /// # Errors
    ///
    /// - [`StoreError::NotFound`] if the project, or the script named by `draft.id`, does not exist in it.
    /// - [`StoreError::Conflict`] if a second setup script would exist, or the name is already used in the project.
    pub fn save_script(&self, project: &ProjectId, draft: &ScriptDraft) -> Result<ProjectInfo, StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        if load_project(&tx, project)?.is_none() {
            return Err(StoreError::NotFound(format!("project {project}")));
        }
        let kind = kind_str(draft.kind);
        // The id this row will have: the existing one for an update, a fresh one for a create.
        let script_id = match &draft.id {
            Some(existing) => {
                let owned: bool = tx.query_row(
                    "SELECT COUNT(*) FROM project_scripts WHERE id = ?1 AND project_id = ?2",
                    params![existing.as_str(), project.as_str()],
                    |row| row.get::<_, i64>(0),
                )? == 1;
                if !owned {
                    return Err(StoreError::NotFound(format!("script {existing}")));
                }
                existing.clone()
            }
            None => ScriptId::new(uuid::Uuid::now_v7().to_string()),
        };
        if draft.kind == ScriptKind::Setup {
            let other_setup: i64 = tx.query_row(
                "SELECT COUNT(*) FROM project_scripts WHERE project_id = ?1 AND kind = 'setup' AND id != ?2",
                params![project.as_str(), script_id.as_str()],
                |row| row.get(0),
            )?;
            if other_setup > 0 {
                return Err(StoreError::Conflict(format!("project {project} already has a setup script")));
            }
        }
        let message = || format!("a script named {:?} already exists in project {project}", draft.name);
        if draft.id.is_some() {
            tx.execute(
                "UPDATE project_scripts SET kind = ?3, name = ?4, command = ?5, sort_order = ?6
                 WHERE id = ?1 AND project_id = ?2",
                params![
                    script_id.as_str(),
                    project.as_str(),
                    kind,
                    draft.name,
                    draft.command,
                    draft.sort_order
                ],
            )
            .map_err(|err| map_constraint(err, message))?;
        } else {
            tx.execute(
                "INSERT INTO project_scripts (id, project_id, kind, name, command, sort_order)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![
                    script_id.as_str(),
                    project.as_str(),
                    kind,
                    draft.name,
                    draft.command,
                    draft.sort_order
                ],
            )
            .map_err(|err| map_constraint(err, message))?;
        }
        let updated =
            load_project(&tx, project)?.ok_or_else(|| StoreError::NotFound(format!("project {project}")))?;
        tx.commit()?;
        Ok(updated)
    }

    /// Deletes a script. The project's other scripts are kept.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if no script with `id` exists.
    pub fn delete_script(&self, id: &ScriptId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let removed = conn.execute("DELETE FROM project_scripts WHERE id = ?1", [id.as_str()])?;
        if removed == 0 {
            return Err(StoreError::NotFound(format!("script {id}")));
        }
        Ok(())
    }

    /// Returns a script and the id of its project, or `None` if it does not exist.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or the stored kind is unknown.
    pub fn get_script(&self, id: &ScriptId) -> Result<Option<(ProjectId, ProjectScript)>, StoreError> {
        let conn = self.conn()?;
        let row = conn
            .query_row(
                &format!("SELECT {SCRIPT_COLUMNS} FROM project_scripts WHERE id = ?1"),
                [id.as_str()],
                script_from_row,
            )
            .optional()?;
        Ok(row.map(|(project, script)| (ProjectId::new(project), script)))
    }

    /// Records the outcome of a finished run: the exit code and the time it ended.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if no script with `script` exists.
    pub fn record_script_run(&self, script: &ScriptId, exit_code: i32, at_ms: i64) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let changed = conn.execute(
            "UPDATE project_scripts SET last_exit_code = ?2, last_run_at_ms = ?3 WHERE id = ?1",
            params![script.as_str(), exit_code, at_ms],
        )?;
        if changed == 0 {
            return Err(StoreError::NotFound(format!("script {script}")));
        }
        Ok(())
    }
}
