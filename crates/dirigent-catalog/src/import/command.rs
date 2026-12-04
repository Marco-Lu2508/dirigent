//! Custom agents from a typed command line. The line is split with POSIX shell-word rules and never run through a
//! shell. Lints catch wrappers that would break the JSON-RPC stream (a TTY, no stdin) and sessions that run
//! through a shell.

use std::collections::BTreeMap;

use dirigent_types::agent::AgentProtocol;
use dirigent_types::catalog::{
    AgentSource, AgentSpec, AuthHints, Launch, Links, LintLevel, PathMap, Quirks, Trust,
};
use dirigent_types::ids::AgentId;

use super::{ImportError, check, reserved_names};
use crate::builtin::Catalog;

/// A finding about a command line. Errors block the entry; warnings are shown.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lint {
    /// How serious the finding is.
    pub level: LintLevel,
    /// What to change.
    pub message: String,
}

/// Choices the caller makes about a command line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CommandOptions {
    /// Overrides the file-system capability. `None` takes the wrapper default.
    pub client_fs: Option<bool>,
    /// Rewrites the session's working directory for a wrapper that sees another path.
    pub path_map: Option<PathMap>,
}

/// Programs that run the agent somewhere else. They default to `client_fs = false`.
const WRAPPERS: [&str; 5] = ["ssh", "docker", "podman", "nerdctl", "kubectl"];
/// Wrappers whose `exec` subcommand must keep stdin open.
const EXEC_WRAPPERS: [&str; 4] = ["docker", "podman", "nerdctl", "kubectl"];
/// Shells that would run the line through `-c`.
const SHELLS: [&str; 4] = ["sh", "bash", "zsh", "dash"];

/// Parses a command line into a custom agent. The program runs with the server's rights; nothing is run here.
///
/// # Errors
///
/// Returns [`ImportError::Command`] for an empty line, unbalanced quotes, a bad env name, an `exec` without `-i`,
/// a TTY request (`-t`, `-tt`, `RequestTTY=yes`), and [`ImportError::Invalid`] for any catalog rule the entry breaks.
pub fn spec_from_command_line(
    id: &AgentId,
    name: &str,
    line: &str,
    env: BTreeMap<String, String>,
    opts: CommandOptions,
) -> Result<(AgentSpec, Vec<Lint>), ImportError> {
    let words =
        shell_words::split(line).map_err(|e| ImportError::Command(format!("unbalanced quoting: {e}")))?;
    let Some(program) = words.first().cloned() else {
        return Err(ImportError::Command("the command line is empty".into()));
    };
    if let Some(bad) = env.keys().find(|key| !is_env_name(key)) {
        return Err(ImportError::Command(format!("env name {bad:?} must match [A-Z_][A-Z0-9_]*")));
    }
    let mut lints = Vec::new();
    check_wrapper(&words, &mut lints)?;
    let wrapper = basename(&program);
    let client_fs = opts.client_fs.or(WRAPPERS.contains(&wrapper).then_some(false));
    let spec = AgentSpec {
        id: id.clone(),
        name: name.to_owned(),
        description: String::new(),
        protocol: AgentProtocol::Acp,
        source: AgentSource::Command,
        registry_id: None,
        aliases: Vec::new(),
        links: Links { docs: String::new(), repository: None },
        license: None,
        trust: Trust::User,
        install: Vec::new(),
        system: None,
        launch: Launch { program: Some(program), args: words[1..].to_vec(), env },
        auth: AuthHints::default(),
        quirks: Quirks { client_fs, path_map: opts.path_map, ..Quirks::default() },
        verified: None,
        todo: Vec::new(),
    };
    check(&spec, false, reserved_names(Catalog::builtin()), false)?;
    Ok((spec, lints))
}

/// The lints and refusals for the wrapper programs (`ssh`, `docker exec`, ...) and shells.
fn check_wrapper(words: &[String], lints: &mut Vec<Lint>) -> Result<(), ImportError> {
    let program = basename(&words[0]);
    if EXEC_WRAPPERS.contains(&program) && words.get(1).map(String::as_str) == Some("exec") {
        let (short, long) = if program == "kubectl" {
            ("cns", &["container", "namespace"][..])
        } else {
            ("euwd", &["env", "workdir", "user", "detach-keys"][..])
        };
        let (seen, _) = scan(words, 2, short, long);
        if !has(&seen, "-i") && !has(&seen, "--stdin") {
            return Err(ImportError::Command(format!(
                "`{program} exec` needs -i: the JSON lines must reach the agent"
            )));
        }
        if has(&seen, "-t") || has(&seen, "--tty") {
            return Err(ImportError::Command(format!("`{program} exec` must not allocate a TTY (-t, -it)")));
        }
    }
    if program == "ssh" {
        let (seen, _) = scan(words, 1, "BbcDEeFIiJLlmOoPpQRSWw", &[]);
        if has(&seen, "-t") {
            return Err(ImportError::Command("ssh -t allocates a TTY and mangles the JSON lines".into()));
        }
        let request_tty = seen.iter().any(|(key, value)| {
            key == "-o"
                && value.as_deref().is_some_and(|v| v.to_ascii_lowercase().starts_with("requesttty="))
                && value.as_deref().is_some_and(|v| !v.to_ascii_lowercase().ends_with("=no"))
        });
        if request_tty {
            return Err(ImportError::Command("ssh RequestTTY allocates a TTY; remove it".into()));
        }
        let batch = seen.iter().any(|(key, value)| {
            key == "-o" && value.as_deref().is_some_and(|v| v.eq_ignore_ascii_case("BatchMode=yes"))
        });
        if !has(&seen, "-T") && !batch {
            lints.push(Lint {
                level: LintLevel::Warn,
                message: "ssh without -T or -o BatchMode=yes: a password prompt would swallow the handshake"
                    .into(),
            });
        }
    }
    if SHELLS.contains(&program)
        && words.iter().skip(1).take_while(|w| w.starts_with('-')).any(|w| w.contains('c'))
    {
        lints.push(Lint {
            level: LintLevel::Warn,
            message: format!("`{program} -c` runs the agent through a shell; start the agent directly"),
        });
    }
    Ok(())
}

/// Options as the scanner read them: `("-i", None)` for a flag, `("-o", Some("BatchMode=yes"))` for a value.
type Seen = Vec<(String, Option<String>)>;

/// Scans the options of a wrapper from `start`. Returns the options and the index of the first word after them.
/// `short_values` lists the letters that take a value, `long_values` the long options that do. `--` ends the scan.
fn scan(words: &[String], start: usize, short_values: &str, long_values: &[&str]) -> (Seen, usize) {
    let mut seen = Seen::new();
    let mut i = start;
    while let Some(word) = words.get(i) {
        if word == "--" {
            return (seen, i + 1);
        }
        if let Some(long) = word.strip_prefix("--") {
            let (name, inline) = match long.split_once('=') {
                Some((name, value)) => (name, Some(value.to_owned())),
                None => (long, None),
            };
            let takes_value = inline.is_none() && long_values.contains(&name);
            let value = if takes_value { words.get(i + 1).cloned() } else { inline };
            seen.push((format!("--{name}"), value));
            i += if takes_value { 2 } else { 1 };
        } else if word.len() > 1 && word.starts_with('-') {
            i += 1;
            for (pos, letter) in word[1..].char_indices() {
                let key = format!("-{letter}");
                if short_values.contains(letter) {
                    let rest = &word[1 + pos + letter.len_utf8()..];
                    if rest.is_empty() {
                        seen.push((key, words.get(i).cloned()));
                        i += 1;
                    } else {
                        seen.push((key, Some(rest.to_owned())));
                    }
                    break;
                }
                seen.push((key, None));
            }
        } else {
            break;
        }
    }
    (seen, i)
}

fn has(seen: &Seen, key: &str) -> bool {
    seen.iter().any(|(k, _)| k == key)
}

fn basename(program: &str) -> &str {
    program.rsplit('/').next().unwrap_or(program)
}

fn is_env_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_uppercase() || c == '_')
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}
