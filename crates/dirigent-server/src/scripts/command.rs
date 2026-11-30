//! The command a script run starts: `sh -c` in the project folder, in its own process group, with no stdin and without
//! the server's own `DIRIGENT_*` variables.

use std::ffi::OsString;
use std::process::Stdio;

use tokio::process::Command;

/// Prefix of the variables the server owns. None of them reach a script.
const OWN_PREFIX: &str = "DIRIGENT_";

/// Builds the command of one run over the inherited environment `inherited`.
///
/// The script's standard error is merged into its standard output by the shell, so only stdout is piped.
#[must_use]
pub fn build_command<I>(project_path: &str, project_name: &str, command: &str, inherited: I) -> Command
where
    I: IntoIterator<Item = (OsString, OsString)>,
{
    let mut cmd = Command::new("sh");
    cmd.arg("-c").arg(format!("exec 2>&1; {command}"));
    cmd.current_dir(project_path);
    for (key, _) in inherited {
        if key.to_string_lossy().starts_with(OWN_PREFIX) {
            cmd.env_remove(key);
        }
    }
    cmd.env("DIRIGENT_PROJECT_PATH", project_path);
    cmd.env("DIRIGENT_PROJECT_NAME", project_name);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::null());
    cmd.process_group(0);
    cmd.kill_on_drop(true);
    cmd
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::ffi::{OsStr, OsString};

    use super::build_command;

    #[test]
    fn own_variables_are_removed_and_project_ones_set() {
        let inherited = vec![
            (OsString::from("DIRIGENT_TOKEN"), OsString::from("not-a-real-token")),
            (OsString::from("PATH"), OsString::from("/usr/bin:/bin")),
        ];
        let cmd = build_command("/tmp/proj", "proj", "pwd", inherited);
        let envs: HashMap<OsString, Option<OsString>> = cmd
            .as_std()
            .get_envs()
            .map(|(key, value)| (key.to_os_string(), value.map(OsStr::to_os_string)))
            .collect();
        assert_eq!(envs.get(OsStr::new("DIRIGENT_TOKEN")), Some(&None));
        assert_eq!(envs.get(OsStr::new("DIRIGENT_PROJECT_PATH")), Some(&Some(OsString::from("/tmp/proj"))));
        assert_eq!(envs.get(OsStr::new("DIRIGENT_PROJECT_NAME")), Some(&Some(OsString::from("proj"))));
    }
}
