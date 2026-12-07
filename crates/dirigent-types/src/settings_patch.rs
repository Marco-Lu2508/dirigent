//! JSON merge patch (RFC 7396) for [`Settings`], and the range checks every settings document must pass.
//! `apply_patch` builds a new value and never changes its receiver, so a refused patch leaves the stored
//! settings as they were.

use serde_json::{Map, Value};

use crate::layout::{LayoutNode, LayoutState};
use crate::media::{
    DESKTOP_FPS_MAX, DESKTOP_FPS_MIN, DESKTOP_QUALITY_MAX, DESKTOP_QUALITY_MIN, validate_voice,
};
use crate::settings::{Settings, SettingsError};
use crate::shortcuts::Chord;

const MIB: u64 = 1024 * 1024;

impl Settings {
    /// Applies an RFC 7396 merge patch and returns the validated result. Objects merge key by key, `null`
    /// removes a key (the field takes its default) and any other value replaces.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError`] naming the dotted path of the key when the patch is not a JSON object, has an
    /// unknown key or a value of the wrong type, or when the patched settings fail [`Settings::validate`].
    pub fn apply_patch(&self, patch: &Value) -> Result<Settings, SettingsError> {
        let Value::Object(_) = patch else {
            return Err(SettingsError("settings patch must be a JSON object".to_owned()));
        };
        // The layout is a tree whose shape changes with each edit, so it cannot be checked against the default's
        // shape or merged key by key. A `layout` value replaces the stored layout as one piece; `null` resets it.
        let mut rest = patch.clone();
        let layout = rest.as_object_mut().and_then(|map| map.remove("layout"));
        let defaults = to_value(&Self::default())?;
        check_patch(&defaults, &defaults, &rest, &mut Vec::new())?;
        let mut merged = to_value(self)?;
        merge(&mut merged, &rest);
        if let Some(layout) = layout {
            merged["layout"] = if layout.is_null() {
                serde_json::to_value(LayoutState::default())
                    .map_err(|error| SettingsError(format!("layout: {error}")))?
            } else {
                let state: LayoutState = serde_json::from_value(layout)
                    .map_err(|error| SettingsError(format!("layout: {error}")))?;
                serde_json::to_value(state).map_err(|error| SettingsError(format!("layout: {error}")))?
            };
        }
        let settings: Settings =
            serde_json::from_value(merged).map_err(|error| SettingsError(format!("settings: {error}")))?;
        settings.validate()?;
        Ok(settings)
    }

    /// Checks the ranges of every bounded value, that project roots are absolute, and that the shortcuts parse
    /// and do not collide.
    ///
    /// # Errors
    ///
    /// Returns [`SettingsError`] naming the dotted path of the first value that is out of range.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let attachments = &self.attachments;
        in_range("attachments.max_image_bytes", &attachments.max_image_bytes, &1024, &(50 * MIB))?;
        in_range("attachments.max_text_bytes", &attachments.max_text_bytes, &1024, &(2 * MIB))?;
        in_range("attachments.max_per_message", &attachments.max_per_message, &1, &20)?;
        in_range(
            "attachments.max_total_bytes",
            &attachments.max_total_bytes,
            &attachments.max_image_bytes,
            &(100 * MIB),
        )?;
        in_range(
            "conversation.fork_replay_max_chars",
            &self.conversation.fork_replay_max_chars,
            &1_000,
            &500_000,
        )?;
        in_range("terminal.scrollback", &self.terminal.scrollback, &1_000, &10_000)?;
        in_range("terminal.idle_minutes", &self.terminal.idle_minutes, &5, &1_440)?;
        validate_layout(&self.layout.root, "layout.root")?;
        self.browser.validate()?;
        let roots = &self.general.project_roots;
        if roots.len() > 32 {
            return Err(SettingsError(format!(
                "general.project_roots: at most 32 roots, got {}",
                roots.len()
            )));
        }
        for (index, root) in roots.iter().enumerate() {
            if !is_absolute(root) {
                return Err(SettingsError(format!(
                    "general.project_roots[{index}]: '{root}' is not an absolute path"
                )));
            }
        }
        let git = &self.git;
        in_range("git.context_lines", &git.context_lines, &0, &20)?;
        let instructions = &git.commit_message_instructions;
        if instructions.chars().count() > 2_000 || instructions.chars().any(|c| c.is_control() && c != '\n') {
            return Err(SettingsError(
                "git.commit_message_instructions: at most 2000 characters, no control characters except newline"
                    .to_owned(),
            ));
        }
        if let Some(author) = &git.author {
            let name_len = author.name.chars().count();
            if !(1..=100).contains(&name_len) || author.name.chars().any(char::is_control) {
                return Err(SettingsError(
                    "git.author.name: 1 to 100 characters, no control characters".to_owned(),
                ));
            }
            let email_len = author.email.chars().count();
            let bad_email = author.email.chars().any(|c| c.is_control() || c == '<' || c == '>');
            if !(3..=200).contains(&email_len) || bad_email {
                return Err(SettingsError(
                    "git.author.email: 3 to 200 characters, no control characters, '<' or '>'".to_owned(),
                ));
            }
        }
        if let Some(converter) = &self.files.office_converter
            && (!is_absolute(converter) || converter.chars().count() > 4096)
        {
            return Err(SettingsError(
                "files.office_converter: an absolute path of at most 4096 characters".to_owned(),
            ));
        }
        self.forge.validate()?;
        in_range("desktop.fps", &self.desktop.fps, &DESKTOP_FPS_MIN, &DESKTOP_FPS_MAX)?;
        in_range("desktop.quality", &self.desktop.quality, &DESKTOP_QUALITY_MIN, &DESKTOP_QUALITY_MAX)?;
        validate_voice(&self.voice)?;
        let shortcuts = [
            ("send", &self.shortcuts.send),
            ("newline", &self.shortcuts.newline),
            ("queue", &self.shortcuts.queue),
            ("steer", &self.shortcuts.steer),
            ("cancel", &self.shortcuts.cancel),
        ];
        for (name, text) in shortcuts {
            Chord::parse(text).map_err(|error| SettingsError(format!("shortcuts.{name}: {error}")))?;
        }
        self.shortcuts.validate().map_err(|error| SettingsError(format!("shortcuts: {error}")))
    }
}

fn to_value(settings: &Settings) -> Result<Value, SettingsError> {
    serde_json::to_value(settings).map_err(|error| SettingsError(format!("settings: {error}")))
}

/// RFC 7396 merge: `null` removes a key, an object merges into the target, anything else replaces it.
fn merge(target: &mut Value, patch: &Value) {
    let Value::Object(patch_map) = patch else {
        *target = patch.clone();
        return;
    };
    if !target.is_object() {
        *target = Value::Object(Map::new());
    }
    let Value::Object(target_map) = target else {
        return;
    };
    for (key, value) in patch_map {
        if value.is_null() {
            target_map.remove(key);
        } else {
            merge(target_map.entry(key.clone()).or_insert(Value::Null), value);
        }
    }
}

/// Walks the patch against the default document. `root` is the whole default document, `base` the default at the
/// current path. Refuses an unknown key, then checks each leaf value by putting it at its path in a copy of `root`
/// and deserialising that, so a wrong type is reported at the path where it occurs.
fn check_patch(
    root: &Value,
    base: &Value,
    patch: &Value,
    trail: &mut Vec<String>,
) -> Result<(), SettingsError> {
    if patch.is_null() {
        return Ok(());
    }
    if let (Value::Object(base_map), Value::Object(changes)) = (base, patch) {
        for (key, value) in changes {
            let Some(base_value) = base_map.get(key) else {
                return Err(SettingsError(format!("{}: unknown setting", dotted(trail, key))));
            };
            trail.push(key.clone());
            check_patch(root, base_value, value, trail)?;
            trail.pop();
        }
        return Ok(());
    }
    let mut probe = root.clone();
    if let Some(slot) = probe.pointer_mut(&format!("/{}", trail.join("/"))) {
        *slot = patch.clone();
    }
    serde_json::from_value::<Settings>(probe)
        .map(|_| ())
        .map_err(|error| SettingsError(format!("{}: {error}", trail.join("."))))
}

fn dotted(path: &[String], key: &str) -> String {
    path.iter().map(String::as_str).chain(std::iter::once(key)).collect::<Vec<_>>().join(".")
}

fn in_range<T: PartialOrd + std::fmt::Display>(
    path: &str,
    value: &T,
    min: &T,
    max: &T,
) -> Result<(), SettingsError> {
    if value < min || value > max {
        return Err(SettingsError(format!("{path}: {value} is outside {min}..={max}")));
    }
    Ok(())
}

/// Checks every split ratio of a layout tree: finite and in 0.1..=0.9. NaN is refused explicitly, because a plain
/// range comparison lets it through.
fn validate_layout(node: &LayoutNode, path: &str) -> Result<(), SettingsError> {
    match node {
        LayoutNode::Split { ratio, a, b, .. } => {
            if !ratio.is_finite() || !(0.1..=0.9).contains(ratio) {
                return Err(SettingsError(format!("{path}.ratio: {ratio} is outside 0.1..=0.9")));
            }
            validate_layout(a, &format!("{path}.a"))?;
            validate_layout(b, &format!("{path}.b"))
        }
        LayoutNode::Pane { .. } => Ok(()),
    }
}

/// Absolute on every platform the server runs on: a leading `/`, a UNC prefix, or a drive letter with a slash.
fn is_absolute(path: &str) -> bool {
    let bytes = path.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'/' | b'\\');
    path.starts_with('/') || path.starts_with("\\\\") || drive
}
