//! Mouse selection as a small state machine over grid cells: press, drag, release. Pure; the glue maps pointer events
//! to cells with `geometry::cell_from_pixel` and shows the resulting [`Selection`] through `grid_runs_overlay`.

use super::grid::Selection;

/// What a pointer event does to the shown selection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelectionChange {
    /// The selection stays as it is.
    Keep,
    /// The selection is removed.
    Clear,
    /// The selection becomes this one.
    Set(Selection),
}

impl SelectionChange {
    /// Applies the change to the selection shown.
    pub fn apply(self, current: &mut Option<Selection>) {
        match self {
            Self::Keep => {}
            Self::Clear => *current = None,
            Self::Set(selection) => *current = Some(selection),
        }
    }
}

/// A drag in progress: the cell where the button went down.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SelectionDrag {
    anchor: Option<(usize, usize)>,
}

impl SelectionDrag {
    /// Button down on a cell: starts a drag and clears the old selection.
    pub fn down(&mut self, cell: (usize, usize)) -> SelectionChange {
        self.anchor = Some(cell);
        SelectionChange::Clear
    }

    /// Pointer moved to a cell. Only a drag that left its first cell makes a selection; a plain click selects nothing.
    pub fn drag(&mut self, cell: (usize, usize)) -> SelectionChange {
        match self.anchor {
            Some(anchor) if anchor != cell => SelectionChange::Set(Selection { start: anchor, end: cell }),
            _ => SelectionChange::Keep,
        }
    }

    /// Button up: ends the drag and keeps whatever selection it made.
    pub fn up(&mut self) {
        self.anchor = None;
    }

    /// Whether a drag is in progress.
    #[must_use]
    pub fn active(&self) -> bool {
        self.anchor.is_some()
    }
}
