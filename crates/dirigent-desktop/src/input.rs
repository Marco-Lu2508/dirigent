//! Input into the virtual desktop (P5 PFM2): the actions, the keysym to keycode map, the XTEST dispatch behind the
//! [`XTestSink`] trait and the per-session token bucket. Pure and tested with a recording sink; the real XTEST sink is
//! not built (the workspace `x11rb` pin has no `xtest` feature and the workspace forbids unsafe code).

use std::time::Duration;

/// One input action for the virtual screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    /// A key press (`down`) or release of an X keysym.
    Key {
        /// The X keysym, for example `0x61` for `a`.
        keysym: u32,
        /// `true` for a press.
        down: bool,
    },
    /// Moves the pointer to a position in pixels.
    Move {
        /// Horizontal position.
        x: u32,
        /// Vertical position.
        y: u32,
    },
    /// A pointer button press or release (1 left, 2 middle, 3 right).
    Button {
        /// The X button number.
        button: u8,
        /// `true` for a press.
        down: bool,
    },
    /// Scroll steps; positive `dy` scrolls down.
    Scroll {
        /// Horizontal steps.
        dx: i32,
        /// Vertical steps.
        dy: i32,
    },
}

/// Why an input action was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum InputError {
    /// No input sink is available for this build.
    #[error("input is not supported by this build")]
    Unsupported,
    /// The keysym has no keycode in the map.
    #[error("the key is not known")]
    UnknownKeysym,
    /// The session is over its event budget.
    #[error("too many input events")]
    RateLimited,
    /// The pointer position does not fit the X protocol.
    #[error("the pointer position is out of range")]
    BadCoordinate,
    /// The button is not one of the three accepted buttons.
    #[error("the button is not known")]
    BadButton,
    /// The sink refused the event.
    #[error("the input could not be sent")]
    SinkFailed,
}

impl InputError {
    /// The stable code of the error as the HTTP routes report it.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            Self::Unsupported => "unsupported",
            Self::UnknownKeysym => "unknown_key",
            Self::RateLimited => "rate_limited",
            Self::BadCoordinate => "bad_coordinate",
            Self::BadButton => "bad_button",
            Self::SinkFailed => "input_failed",
        }
    }
}

/// The XTEST calls the input needs. The real implementation is absent; tests use a recording fake.
pub trait XTestSink {
    /// `XTestFakeKeyEvent`: a key press or release by keycode.
    ///
    /// # Errors
    /// [`InputError::SinkFailed`] when the server refuses the event.
    fn fake_key(&mut self, keycode: u8, down: bool) -> Result<(), InputError>;
    /// `XTestFakeMotionEvent`: the pointer moves to `x`, `y`.
    ///
    /// # Errors
    /// [`InputError::SinkFailed`] when the server refuses the event.
    fn fake_motion(&mut self, x: i16, y: i16) -> Result<(), InputError>;
    /// `XTestFakeButtonEvent`: a pointer button press or release.
    ///
    /// # Errors
    /// [`InputError::SinkFailed`] when the server refuses the event.
    fn fake_button(&mut self, button: u8, down: bool) -> Result<(), InputError>;
}

/// The most scroll steps one action sends; larger values are cut to this.
pub const MAX_SCROLL_STEPS: u32 = 20;

/// Sends one action through the sink. Every XTEST call of the input is made here.
///
/// # Errors
/// [`InputError::UnknownKeysym`], [`InputError::BadCoordinate`], [`InputError::BadButton`] or the sink's error.
pub fn dispatch(sink: &mut dyn XTestSink, action: &Action) -> Result<(), InputError> {
    match *action {
        Action::Key { keysym, down } => {
            let keycode = keycode_of(keysym).ok_or(InputError::UnknownKeysym)?;
            sink.fake_key(keycode, down)
        }
        Action::Move { x, y } => {
            let x = i16::try_from(x).map_err(|_| InputError::BadCoordinate)?;
            let y = i16::try_from(y).map_err(|_| InputError::BadCoordinate)?;
            sink.fake_motion(x, y)
        }
        Action::Button { button, down } => {
            if !(1..=3).contains(&button) {
                return Err(InputError::BadButton);
            }
            sink.fake_button(button, down)
        }
        Action::Scroll { dx, dy } => {
            // X reports the wheel as buttons 4 and 5 (vertical) and 6 and 7 (horizontal): one press and release each step.
            scroll_steps(sink, dy.unsigned_abs(), if dy > 0 { 5 } else { 4 })?;
            scroll_steps(sink, dx.unsigned_abs(), if dx > 0 { 7 } else { 6 })
        }
    }
}

/// Presses and releases `button` `count` times, capped at [`MAX_SCROLL_STEPS`]. A zero count sends nothing.
fn scroll_steps(sink: &mut dyn XTestSink, count: u32, button: u8) -> Result<(), InputError> {
    for _ in 0..count.min(MAX_SCROLL_STEPS) {
        sink.fake_button(button, true)?;
        sink.fake_button(button, false)?;
    }
    Ok(())
}

/// The keycode of a keysym for the US layout (evdev keycodes plus 8). Shift is not sent, so an uppercase letter maps to
/// the key of its lowercase form. Returns `None` for any keysym outside the table.
#[must_use]
pub fn keycode_of(keysym: u32) -> Option<u8> {
    const LETTERS: [u8; 26] = [
        38, 56, 54, 40, 26, 41, 42, 43, 31, 44, 45, 46, 58, 57, 32, 33, 24, 27, 39, 28, 30, 55, 25, 53, 29,
        52,
    ];
    match keysym {
        0x61..=0x7a => Some(LETTERS[(keysym - 0x61) as usize]),
        0x41..=0x5a => Some(LETTERS[(keysym - 0x41) as usize]),
        0x31..=0x39 => Some(u8::try_from(keysym - 0x31 + 10).ok()?),
        0x30 => Some(19),
        0x20 => Some(65),
        0xff0d => Some(36),
        0xff1b => Some(9),
        0xff08 => Some(22),
        0xff09 => Some(23),
        0xff51 => Some(113),
        0xff52 => Some(111),
        0xff53 => Some(114),
        0xff54 => Some(116),
        0xffe1 => Some(50),
        0xffe3 => Some(37),
        0xffe9 => Some(64),
        _ => None,
    }
}

/// The keysym of a key name as the UI sends it: a single ASCII letter or digit, or a name such as `Return` or
/// `Enter`. Returns `None` for any other name.
#[must_use]
pub fn keysym_of_name(name: &str) -> Option<u32> {
    let mut chars = name.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && c.is_ascii_alphanumeric()
    {
        return Some(u32::from(c));
    }
    Some(match name {
        "Return" | "Enter" => 0xff0d,
        "Escape" => 0xff1b,
        "BackSpace" => 0xff08,
        "Tab" => 0xff09,
        "space" | " " => 0x20,
        "ArrowLeft" | "Left" => 0xff51,
        "ArrowUp" | "Up" => 0xff52,
        "ArrowRight" | "Right" => 0xff53,
        "ArrowDown" | "Down" => 0xff54,
        "Shift" => 0xffe1,
        "Control" => 0xffe3,
        "Alt" => 0xffe9,
        _ => return None,
    })
}

/// Budget of input events: 50 per second, as a token bucket. One token costs 20 ms of credit; the credit holds at most
/// one second, so a full bucket passes 50 events in the same instant. The clock is injected: callers pass the elapsed
/// time since any fixed origin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RateLimiter {
    credit: Duration,
    last: Duration,
}

/// Events per second a session may send.
pub const RATE_PER_SECOND: u32 = 50;
/// Credit one event costs.
const COST: Duration = Duration::from_millis(1000 / 50);
/// Credit the bucket holds at most.
const CAP: Duration = Duration::from_secs(1);

impl RateLimiter {
    /// A full bucket at `now`.
    #[must_use]
    pub fn new(now: Duration) -> Self {
        Self { credit: CAP, last: now }
    }

    /// Takes one token at `now`: `Ok` when an event may pass, [`InputError::RateLimited`] otherwise.
    ///
    /// # Errors
    /// [`InputError::RateLimited`] when the bucket is empty.
    pub fn take(&mut self, now: Duration) -> Result<(), InputError> {
        let elapsed = now.saturating_sub(self.last);
        self.last = now;
        self.credit = (self.credit + elapsed).min(CAP);
        if self.credit >= COST {
            self.credit -= COST;
            Ok(())
        } else {
            Err(InputError::RateLimited)
        }
    }
}
