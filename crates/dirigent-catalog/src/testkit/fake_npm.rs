//! Fake npm for tests: a shell script that logs its argv and environment as JSON lines and fakes the install layout.

use std::path::{Path, PathBuf};

/// Describes the fake: the package and bin it "installs", the integrity it writes into the lockfile, and whether it
/// creates the bin at all.
#[derive(Debug, Clone)]
pub struct FakeNpm {
    /// Package name the fake installs.
    pub package: String,
    /// Exact version written into the lockfile.
    pub version: String,
    /// Program name created under `node_modules/.bin`.
    pub bin: String,
    /// Integrity written into `package-lock.json` for the package.
    pub integrity: String,
    /// When false, `install` creates no bin, so the bin check fails.
    pub create_bin: bool,
    /// File that receives one JSON line per run.
    pub log: PathBuf,
}

impl FakeNpm {
    /// Writes the script to `dir/npm` and returns its path.
    ///
    /// # Errors
    ///
    /// Returns an I/O error when the script cannot be written or made executable.
    pub fn write(&self, dir: &Path) -> std::io::Result<PathBuf> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("npm");
        std::fs::write(&path, self.script())?;
        make_executable(&path)?;
        Ok(path)
    }

    fn script(&self) -> String {
        let create = if self.create_bin { "1" } else { "0" };
        format!(
            r#"#!/bin/sh
# Fake npm: logs argv and environment, then fakes the install layout.
LOG='{log}'
esc() {{ printf '%s' "$1" | sed -e 's/\\/\\\\/g' -e 's/"/\\"/g'; }}
args=""
for a in "$@"; do
  if [ -n "$args" ]; then args="$args,"; fi
  args="$args\"$(esc "$a")\""
done
printf '{{"argv":[%s],"env":{{"PATH":"%s","NPM_CONFIG_USERCONFIG":"%s","NPM_CONFIG_GLOBALCONFIG":"%s","NODE_OPTIONS":"%s","DIRIGENT_TOKEN":"%s"}},"cwd":"%s"}}\n' \
  "$args" "$(esc "$PATH")" "$(esc "$NPM_CONFIG_USERCONFIG")" "$(esc "$NPM_CONFIG_GLOBALCONFIG")" "$(esc "${{NODE_OPTIONS-unset}}")" "$(esc "${{DIRIGENT_TOKEN-unset}}")" "$(esc "$(pwd)")" >> "$LOG"
if [ "$1" = "install" ]; then
  mkdir -p 'node_modules/{pkg}' 'node_modules/.bin'
  printf '%s' '{{"lockfileVersion":3,"packages":{{"node_modules/{pkg}":{{"version":"{ver}","integrity":"{int}"}}}}}}' > package-lock.json
  req=$(sed -n 's/.*"{pkg}": *"\([^"]*\)".*/\1/p' package.json | head -n 1)
  if [ -n "$req" ] && [ "$req" != "{ver}" ]; then
    sed "s/\"version\":\"{ver}\"/\"version\":\"$req\"/" package-lock.json > package-lock.json.tmp && mv package-lock.json.tmp package-lock.json
  fi
  if [ "{create}" = "1" ]; then
    printf '#!/bin/sh\necho fake\n' > 'node_modules/.bin/{bin}'
    chmod 755 'node_modules/.bin/{bin}'
  fi
fi
exit 0
"#,
            log = self.log.display(),
            pkg = self.package,
            ver = self.version,
            int = self.integrity,
            bin = self.bin,
            create = create,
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
