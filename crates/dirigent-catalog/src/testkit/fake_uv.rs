//! Fake uv for tests: a shell script that logs its argv and the environment it was given as JSON lines, and fakes
//! `uv tool install` by creating executables in `UV_TOOL_BIN_DIR`.

use std::path::{Path, PathBuf};

/// Describes the fake: which programs `tool install` creates and where the run log goes.
#[derive(Debug, Clone)]
pub struct FakeUv {
    /// Program names created in `UV_TOOL_BIN_DIR` by `tool install`. Empty creates none.
    pub bins: Vec<String>,
    /// Version printed by `--version`.
    pub version: String,
    /// When set, `tool install` exits 1 with this message on stderr and creates nothing.
    pub fail_with: Option<String>,
    /// File that receives one JSON line per run: `argv`, the four `UV_*` variables, `HOME` and `PATH`.
    pub log: PathBuf,
}

impl FakeUv {
    /// Writes the script to `dir/uv` and returns its path.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the script cannot be written or made executable.
    pub fn write(&self, dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("uv");
        std::fs::write(&path, self.script())?;
        make_executable(&path)?;
        Ok(path)
    }

    /// The script text, for packing into a fixture runtime archive.
    #[must_use]
    pub fn script(&self) -> String {
        let mut bins = self.bins.iter().map(|b| format!("  mk '{b}'")).collect::<Vec<_>>().join("\n");
        bins.push('\n');
        let fail = self
            .fail_with
            .as_deref()
            .map_or_else(String::new, |msg| format!("  echo '{}' >&2\n  exit 1\n", msg.replace('\'', "")));
        format!(
            r#"#!/bin/sh
# Fake uv: logs argv and environment, then fakes `tool install`.
LOG='{log}'
esc() {{ printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'; }}
mk() {{ printf '#!/bin/sh\necho fake\n' > "$UV_TOOL_BIN_DIR/$1"; chmod 755 "$UV_TOOL_BIN_DIR/$1"; }}
if [ "$1" = "--version" ]; then echo 'uv {ver}'; exit 0; fi
args=""
for a in "$@"; do
  if [ -n "$args" ]; then args="$args,"; fi
  args="$args\"$(esc "$a")\""
done
printf '{{"argv":[%s],"env":{{"UV_TOOL_DIR":"%s","UV_TOOL_BIN_DIR":"%s","UV_CACHE_DIR":"%s","UV_PYTHON_INSTALL_DIR":"%s","HOME":"%s","PATH":"%s"}}}}\n' \
  "$args" "$(esc "$UV_TOOL_DIR")" "$(esc "$UV_TOOL_BIN_DIR")" "$(esc "$UV_CACHE_DIR")" \
  "$(esc "$UV_PYTHON_INSTALL_DIR")" "$(esc "$HOME")" "$(esc "$PATH")" >> "$LOG"
if [ "$1" = "tool" ] && [ "$2" = "install" ]; then
{fail}  mkdir -p "$UV_TOOL_BIN_DIR" "$UV_TOOL_DIR"
{bins}fi
exit 0
"#,
            log = self.log.display(),
            ver = self.version,
        )
    }
}

#[cfg(unix)]
fn make_executable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
}

#[cfg(not(unix))]
fn make_executable(_path: &Path) -> std::io::Result<()> {
    Ok(())
}
