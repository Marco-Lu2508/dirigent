//! Anonymisation of recorded frames: temp paths become `/work`, `/agent` and `/tmp`, and the user name and
//! uid are replaced, so fixtures do not reveal this machine.

use serde_json::Value;

/// Replacement for the user's name in recorded frames.
pub const USER_PLACEHOLDER: &str = "user";

/// Replacement for the numeric uid.
pub const UID_PLACEHOLDER: u32 = 1000;

/// Context that rewrites the paths and identities of one recording.
pub struct Anonymiser {
    /// Temp root of the harness run.
    pub tmp_root: String,
    /// Directory the binary under test was run from.
    pub binary_dir: Option<String>,
    /// The real `$HOME` of the machine that ran the binary, if known.
    pub home: Option<String>,
    /// The real user name, if known.
    pub user: Option<String>,
    /// The real numeric uid, if known.
    pub uid: Option<u32>,
}

impl Anonymiser {
    /// Rewrites every string in `value` in place.
    pub fn apply(&self, value: &mut Value) {
        match value {
            Value::String(s) => *s = self.rewrite(s),
            Value::Array(items) => items.iter_mut().for_each(|item| self.apply(item)),
            Value::Object(map) => map.values_mut().for_each(|item| self.apply(item)),
            _ => {}
        }
    }

    /// Rewrites one string. Order matters: the most specific paths go first.
    pub fn rewrite(&self, text: &str) -> String {
        let root = self.tmp_root.trim_end_matches('/');
        let mut out = text.to_owned();
        if let Some(dir) = self.binary_dir.as_deref().filter(|d| d.len() > 1) {
            out = out.replace(dir, "/bin");
        }
        if let Some(uid) = self.uid {
            out = out.replace(&format!("prime-agent-{uid}"), &format!("prime-agent-{UID_PLACEHOLDER}"));
        }
        out = out.replace(&format!("{root}/agent"), "/agent");
        out = out.replace(&format!("{root}/work"), "/work");
        out = out.replace(&format!("{root}/tmp"), "/tmp");
        out = out.replace(root, "/tmp");
        if let Some(home) = self.home.as_deref().filter(|h| h.len() > 1) {
            out = out.replace(home, "/home");
        }
        if let Some(user) = self.user.as_deref().filter(|u| u.len() >= 3) {
            out = out.replace(user, USER_PLACEHOLDER);
        }
        out
    }
}
