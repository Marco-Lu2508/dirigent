//! Project rows: registration, listing, updates and removal. Scripts live in [`crate::scripts`].

use std::collections::HashMap;

use dirigent_types::{AgentId, ProjectId, ProjectInfo, ProjectScript, ScriptId, ScriptKind};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::StoreError;
use crate::store::Store;

/// A project to register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewProject {
    /// Canonical absolute folder path; unique across projects.
    pub path: String,
    /// Display name.
    pub name: String,
    /// Colour as `#rrggbb`, if any.
    pub color: Option<String>,
    /// Agent preselected for new sessions, if any.
    pub default_agent: Option<AgentId>,
    /// Position in lists; lower comes first.
    pub sort_order: i64,
}

/// Changes to a project. `None` keeps a field. Colour and default agent are `Option<Option<..>>`, so `Some(None)`
/// clears them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectPatch {
    /// New display name.
    pub name: Option<String>,
    /// New colour, or `Some(None)` to clear it.
    pub color: Option<Option<String>>,
    /// New default agent, or `Some(None)` to clear it.
    pub default_agent: Option<Option<AgentId>>,
    /// New position in lists.
    pub sort_order: Option<i64>,
}

/// Column list shared by project queries, in the order [`project_from_row`] reads them.
const PROJECT_COLUMNS: &str = "id, name, path, color, default_agent, sort_order, created_at_ms";

/// Column list shared by script queries, in the order [`script_from_row`] reads them.
pub(crate) const SCRIPT_COLUMNS: &str = "id, project_id, kind, name, command, sort_order, last_exit_code";

/// Setup scripts first, then by `sort_order`, then by name.
pub(crate) const SCRIPT_ORDER: &str = "CASE kind WHEN 'setup' THEN 0 ELSE 1 END, sort_order, name";

fn project_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<ProjectInfo> {
    let default_agent: Option<String> = row.get(4)?;
    Ok(ProjectInfo {
        id: ProjectId::new(row.get::<_, String>(0)?),
        name: row.get(1)?,
        path: row.get(2)?,
        color: row.get(3)?,
        default_agent: default_agent.map(AgentId::new),
        sort_order: row.get(5)?,
        scripts: Vec::new(),
        created_at_ms: row.get(6)?,
    })
}

/// Reads one row of [`SCRIPT_COLUMNS`]. Returns the owning project's id with the script.
pub(crate) fn script_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, ProjectScript)> {
    let kind: String = row.get(2)?;
    let script = ProjectScript {
        id: ScriptId::new(row.get::<_, String>(0)?),
        kind: parse_kind(2, &kind)?,
        name: row.get(3)?,
        command: row.get(4)?,
        sort_order: row.get(5)?,
        last_exit_code: row.get(6)?,
    };
    Ok((row.get(1)?, script))
}

/// The stored text of a script kind; matches the `CHECK` in migration 0002.
pub(crate) fn kind_str(kind: ScriptKind) -> &'static str {
    match kind {
        ScriptKind::Setup => "setup",
        ScriptKind::Run => "run",
    }
}

/// Decodes a stored script kind. An unknown value is a read error for the column, not a panic.
fn parse_kind(column: usize, raw: &str) -> rusqlite::Result<ScriptKind> {
    match raw {
        "setup" => Ok(ScriptKind::Setup),
        "run" => Ok(ScriptKind::Run),
        other => Err(rusqlite::Error::FromSqlConversionFailure(
            column,
            rusqlite::types::Type::Text,
            format!("unknown script kind {other:?}").into(),
        )),
    }
}

/// Maps a unique or foreign-key violation to [`StoreError::Conflict`]; other errors pass through.
pub(crate) fn map_constraint(err: rusqlite::Error, message: impl FnOnce() -> String) -> StoreError {
    match &err {
        rusqlite::Error::SqliteFailure(failure, _)
            if failure.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            StoreError::Conflict(message())
        }
        _ => StoreError::Sqlite(err),
    }
}

/// Loads one project with its scripts, or `None` if it does not exist.
pub(crate) fn load_project(conn: &Connection, id: &ProjectId) -> Result<Option<ProjectInfo>, StoreError> {
    let found = conn
        .query_row(
            &format!("SELECT {PROJECT_COLUMNS} FROM projects WHERE id = ?1"),
            [id.as_str()],
            project_from_row,
        )
        .optional()?;
    let Some(mut project) = found else {
        return Ok(None);
    };
    let mut stmt = conn.prepare(&format!(
        "SELECT {SCRIPT_COLUMNS} FROM project_scripts WHERE project_id = ?1 ORDER BY {SCRIPT_ORDER}"
    ))?;
    project.scripts = stmt
        .query_map([id.as_str()], script_from_row)?
        .map(|row| row.map(|(_, script)| script))
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(Some(project))
}

impl Store {
    /// Registers a folder as a project and returns it without scripts.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Conflict`] if another project already has `new.path`. Fails if the database cannot be
    /// written.
    pub fn add_project(&self, new: &NewProject, now_ms: i64) -> Result<ProjectInfo, StoreError> {
        let id = ProjectId::new(uuid::Uuid::now_v7().to_string());
        let conn = self.conn()?;
        conn.execute(
            "INSERT INTO projects (id, name, path, color, default_agent, sort_order, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
            params![
                id.as_str(),
                new.name,
                new.path,
                new.color,
                new.default_agent.as_ref().map(AgentId::as_str),
                new.sort_order,
                now_ms,
            ],
        )
        .map_err(|err| map_constraint(err, || format!("project path {} is already registered", new.path)))?;
        Ok(ProjectInfo {
            id,
            name: new.name.clone(),
            path: new.path.clone(),
            color: new.color.clone(),
            default_agent: new.default_agent.clone(),
            sort_order: new.sort_order,
            scripts: Vec::new(),
            created_at_ms: now_ms,
        })
    }

    /// Returns one project with its scripts, or `None` if it does not exist.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored script kind is unknown.
    pub fn get_project(&self, id: &ProjectId) -> Result<Option<ProjectInfo>, StoreError> {
        let conn = self.conn()?;
        load_project(&conn, id)
    }

    /// Lists every project by `sort_order`, then creation time. Each project's scripts are embedded, setup first.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be read or a stored script kind is unknown.
    pub fn list_projects(&self) -> Result<Vec<ProjectInfo>, StoreError> {
        let conn = self.conn()?;
        let mut scripts: HashMap<String, Vec<ProjectScript>> = HashMap::new();
        let mut script_stmt =
            conn.prepare(&format!("SELECT {SCRIPT_COLUMNS} FROM project_scripts ORDER BY {SCRIPT_ORDER}"))?;
        for row in script_stmt.query_map([], script_from_row)? {
            let (project_id, script) = row?;
            scripts.entry(project_id).or_default().push(script);
        }
        let mut stmt = conn.prepare(&format!(
            "SELECT {PROJECT_COLUMNS} FROM projects ORDER BY sort_order, created_at_ms, id"
        ))?;
        let mut projects = stmt.query_map([], project_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        for project in &mut projects {
            if let Some(list) = scripts.remove(project.id.as_str()) {
                project.scripts = list;
            }
        }
        Ok(projects)
    }

    /// Applies `patch` to a project and returns it with its scripts.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the project does not exist.
    pub fn update_project(
        &self,
        id: &ProjectId,
        patch: &ProjectPatch,
        now_ms: i64,
    ) -> Result<ProjectInfo, StoreError> {
        let mut conn = self.conn()?;
        let tx = conn.transaction()?;
        let current = load_project(&tx, id)?.ok_or_else(|| StoreError::NotFound(format!("project {id}")))?;
        let name = patch.name.clone().unwrap_or(current.name);
        let color = patch.color.clone().unwrap_or(current.color);
        let default_agent = patch.default_agent.clone().unwrap_or(current.default_agent);
        let sort_order = patch.sort_order.unwrap_or(current.sort_order);
        tx.execute(
            "UPDATE projects SET name = ?2, color = ?3, default_agent = ?4, sort_order = ?5, updated_at_ms = ?6
             WHERE id = ?1",
            params![id.as_str(), name, color, default_agent.as_ref().map(AgentId::as_str), sort_order, now_ms],
        )?;
        let updated = load_project(&tx, id)?.ok_or_else(|| StoreError::NotFound(format!("project {id}")))?;
        tx.commit()?;
        Ok(updated)
    }

    /// Removes a project. Its scripts go with it, and sessions that belonged to it keep their rows with no project.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotFound`] if the project does not exist.
    pub fn remove_project(&self, id: &ProjectId) -> Result<(), StoreError> {
        let conn = self.conn()?;
        let removed = conn.execute("DELETE FROM projects WHERE id = ?1", [id.as_str()])?;
        if removed == 0 {
            return Err(StoreError::NotFound(format!("project {id}")));
        }
        Ok(())
    }

    /// Clears the project of every session that belongs to `id` and returns how many sessions changed. The sessions
    /// themselves are kept. One statement, so either every link is cleared or none is.
    ///
    /// # Errors
    ///
    /// Fails if the database cannot be written.
    pub fn clear_project_links(&self, id: &ProjectId) -> Result<usize, StoreError> {
        let conn = self.conn()?;
        let changed =
            conn.execute("UPDATE sessions SET project_id = NULL WHERE project_id = ?1", [id.as_str()])?;
        Ok(changed)
    }
}
