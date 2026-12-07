//! The focus model: exactly one region holds focus at a time, and the palette traps focus while it is open.
//!
//! The model is a value, so tests check it directly instead of reading the DOM.

/// A region that can hold focus.
// `TerminalGrid` and `Splitter` are set by the terminal and splitter components, which TERM16 does not mount yet.
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    /// The command palette overlay.
    Palette,
    /// The open dock panel.
    Panel,
    /// The terminal grid.
    TerminalGrid,
    /// The splitter between two panes.
    Splitter,
}

/// Where focus is, and the regions to return to when an overlay closes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Focus {
    current: Region,
    stack: Vec<Region>,
}

impl Focus {
    /// Starts with `region` focused and nothing to return to.
    #[must_use]
    pub fn new(region: Region) -> Self {
        Self { current: region, stack: Vec::new() }
    }

    /// The focused region.
    #[must_use]
    pub fn current(&self) -> Region {
        self.current
    }

    /// Moves focus to `region`. Ignored while the palette is open.
    // Called by the terminal and splitter components once mounted; the tests call it now.
    #[allow(dead_code)]
    pub fn focus(&mut self, region: Region) {
        if self.current != Region::Palette {
            self.current = region;
        }
    }

    /// Opens the palette: remembers the focused region and moves focus into the palette.
    pub fn open_palette(&mut self) {
        if self.current != Region::Palette {
            self.stack.push(self.current);
            self.current = Region::Palette;
        }
    }

    /// Closes the palette and returns focus to the region that had it before. Does nothing when closed.
    pub fn close_palette(&mut self) {
        if self.current == Region::Palette {
            self.current = self.stack.pop().unwrap_or(Region::Panel);
        }
    }

    /// Tab handling. While the palette is open, Tab stays in the palette. Tab cycles inside the panel only when the
    /// panel is focused. Returns true when the Tab was consumed here and the browser default must be prevented.
    #[must_use]
    pub fn tab(&self) -> bool {
        match self.current {
            Region::Palette | Region::Panel => true,
            Region::TerminalGrid | Region::Splitter => false,
        }
    }
}

/// Whether a chord belongs to the app or to the focused region. App chords use `Ctrl-Shift-` (`Mod+Shift+` on the
/// canonical side); every other `Ctrl-` chord goes to the terminal grid when it is focused.
#[must_use]
pub fn is_app_chord(canonical: &str) -> bool {
    canonical.starts_with("Mod+Shift+")
}
