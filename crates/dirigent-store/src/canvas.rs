//! Canvas boards and their items (P4, PB12): boards in `canvas_boards` and items in `canvas_items` (migration 0010).
//!
//! Item text and coordinates come from the browser, so every coordinate must be finite and every `ref_id` bounded.
//! A board holds at most [`MAX_ITEMS_PER_BOARD`] items (decision D13).

use dirigent_types::{BoardId, CanvasItem, CanvasKind};
use rusqlite::params;

use crate::error::StoreError;
use crate::sessions::{parse_snake, snake};
use crate::store::Store;

/// Most items one board may hold (D13).
pub const MAX_ITEMS_PER_BOARD: i64 = 200;

/// Longest accepted `ref_id`, in bytes.
pub const MAX_REF_ID_BYTES: usize = 128;

/// Errors of the canvas store.
#[derive(Debug, thiserror::Error)]
pub enum CanvasError {
    /// The board already holds [`MAX_ITEMS_PER_BOARD`] items.
    #[error("board is full (200 items)")]
    BoardFull,
    /// A coordinate is NaN or infinite.
    #[error("coordinate is not finite")]
    BadCoordinate,
    /// The `ref_id` is empty or longer than [`MAX_REF_ID_BYTES`].
    #[error("ref_id must be 1 to 128 bytes")]
    BadRefId,
    /// No item with that identifier exists on the board.
    #[error("canvas item not found: {0}")]
    NotFound(u64),
    /// The underlying store failed.
    #[error(transparent)]
    Store(#[from] StoreError),
}

impl From<rusqlite::Error> for CanvasError {
    fn from(err: rusqlite::Error) -> Self {
        Self::Store(StoreError::Sqlite(err))
    }
}

/// Canvas reads and writes of a [`Store`]. Obtain it with [`Store::canvas`].
#[derive(Debug, Clone, Copy)]
pub struct CanvasStore<'a> {
    store: &'a Store,
}

impl Store {
    /// The canvas boards and items of this store.
    #[must_use]
    pub fn canvas(&self) -> CanvasStore<'_> {
        CanvasStore { store: self }
    }
}

/// Rejects NaN and infinite coordinates.
fn check_coords(values: &[f64]) -> Result<(), CanvasError> {
    if values.iter().all(|value| value.is_finite()) { Ok(()) } else { Err(CanvasError::BadCoordinate) }
}

/// Converts a caller-chosen item identifier to the signed column type.
fn to_column_id(id: u64) -> Result<i64, CanvasError> {
    i64::try_from(id)
        .map_err(|_| CanvasError::Store(StoreError::Rejected("item id is out of range".to_owned())))
}

/// A row of `canvas_items` as read from the database, before its typed fields are parsed.
type RawItem = (i64, String, f64, f64, f64, f64, i32, String);

impl CanvasStore<'_> {
    /// Creates an empty board named `name` and returns its identifier.
    ///
    /// # Errors
    ///
    /// Returns a database error if the row cannot be written.
    pub fn create_board(&self, name: &str) -> Result<BoardId, CanvasError> {
        let id = BoardId::new(uuid::Uuid::now_v7().to_string());
        let conn = self.store.conn()?;
        conn.prepare_cached("INSERT INTO canvas_boards (id, name) VALUES (?1, ?2)")?
            .execute(params![id.as_str(), name])?;
        Ok(id)
    }

    /// Lists every board, in creation order.
    ///
    /// # Errors
    ///
    /// Returns a database error if the table cannot be read.
    pub fn list_boards(&self) -> Result<Vec<BoardId>, CanvasError> {
        let conn = self.store.conn()?;
        let ids = conn
            .prepare_cached("SELECT id FROM canvas_boards ORDER BY rowid ASC")?
            .query_map([], |row| row.get::<_, String>(0))?
            .map(|row| row.map(BoardId::new))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(ids)
    }

    /// Adds `item` to `board`. The item keeps the identifier it carries and must be unique on the board.
    ///
    /// # Errors
    ///
    /// Returns [`CanvasError::BadCoordinate`] for a NaN or infinite value, [`CanvasError::BadRefId`] for an empty
    /// or over-long `ref_id`, and [`CanvasError::BoardFull`] when the board already holds 200 items.
    pub fn add_item(&self, board: &BoardId, item: CanvasItem) -> Result<(), CanvasError> {
        let CanvasItem { id, kind, x, y, w, h, z, ref_id } = item;
        check_coords(&[x, y, w, h])?;
        if ref_id.is_empty() || ref_id.len() > MAX_REF_ID_BYTES {
            return Err(CanvasError::BadRefId);
        }
        let column_id = to_column_id(id)?;
        let kind = snake(&kind)?;
        let mut conn = self.store.conn()?;
        let tx = conn.transaction()?;
        let count: i64 =
            tx.query_row("SELECT COUNT(*) FROM canvas_items WHERE board_id = ?1", [board.as_str()], |row| {
                row.get(0)
            })?;
        if count >= MAX_ITEMS_PER_BOARD {
            return Err(CanvasError::BoardFull);
        }
        tx.prepare_cached(
            "INSERT INTO canvas_items (board_id, id, kind, x, y, w, h, z, ref_id)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        )?
        .execute(params![board.as_str(), column_id, kind, x, y, w, h, z, ref_id])?;
        tx.commit()?;
        Ok(())
    }

    /// Moves item `id` on `board` to `(x, y)`. The size and stacking order are unchanged.
    ///
    /// # Errors
    ///
    /// Returns [`CanvasError::BadCoordinate`] for a NaN or infinite value (the stored position stays as it was) and
    /// [`CanvasError::NotFound`] if the board has no item with that identifier.
    pub fn move_item(&self, board: &BoardId, id: u64, x: f64, y: f64) -> Result<(), CanvasError> {
        check_coords(&[x, y])?;
        let column_id = to_column_id(id)?;
        let conn = self.store.conn()?;
        let changed = conn
            .prepare_cached("UPDATE canvas_items SET x = ?3, y = ?4 WHERE board_id = ?1 AND id = ?2")?
            .execute(params![board.as_str(), column_id, x, y])?;
        if changed == 0 {
            return Err(CanvasError::NotFound(id));
        }
        Ok(())
    }

    /// Removes item `id` from `board`. Removing an unknown identifier changes nothing and returns `Ok(())`.
    ///
    /// # Errors
    ///
    /// Returns a database error if the row cannot be deleted.
    pub fn remove_item(&self, board: &BoardId, id: u64) -> Result<(), CanvasError> {
        let column_id = to_column_id(id)?;
        let conn = self.store.conn()?;
        conn.prepare_cached("DELETE FROM canvas_items WHERE board_id = ?1 AND id = ?2")?
            .execute(params![board.as_str(), column_id])?;
        Ok(())
    }

    /// The items of `board`, lowest `z` first and by identifier within equal `z`.
    ///
    /// # Errors
    ///
    /// Returns a database error if the table cannot be read, or a rejection if a stored row is invalid.
    pub fn items(&self, board: &BoardId) -> Result<Vec<CanvasItem>, CanvasError> {
        let conn = self.store.conn()?;
        let rows: Vec<RawItem> = conn
            .prepare_cached(
                "SELECT id, kind, x, y, w, h, z, ref_id FROM canvas_items
                 WHERE board_id = ?1 ORDER BY z ASC, id ASC",
            )?
            .query_map([board.as_str()], |row| {
                Ok((
                    row.get(0)?,
                    row.get(1)?,
                    row.get(2)?,
                    row.get(3)?,
                    row.get(4)?,
                    row.get(5)?,
                    row.get(6)?,
                    row.get(7)?,
                ))
            })?
            .collect::<Result<_, _>>()?;
        rows.into_iter().map(decode).collect()
    }
}

/// Turns a stored row back into a [`CanvasItem`].
fn decode(raw: RawItem) -> Result<CanvasItem, CanvasError> {
    let (id, kind, left, top, width, height, z, ref_id) = raw;
    let kind: CanvasKind = parse_snake(&kind)?;
    let id = u64::try_from(id)
        .map_err(|_| CanvasError::Store(StoreError::Rejected("stored item id is negative".to_owned())))?;
    Ok(CanvasItem { id, kind, x: left, y: top, w: width, h: height, z, ref_id })
}
