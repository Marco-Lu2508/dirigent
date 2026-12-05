//! The `ControlMaster` socket path must fit into a Unix socket address; a directory that is too long is refused with
//! the length and the advice to shorten it.

use std::path::PathBuf;

use dirigent_hermes::{HermesError, SshTarget};

fn target(control_dir: &str) -> SshTarget {
    SshTarget {
        destination: "dirigent@hermes.example.org".to_owned(),
        program: "hermes".to_owned(),
        known_hosts: PathBuf::from("/data/ssh/known_hosts"),
        control_dir: PathBuf::from(control_dir),
    }
}

#[test]
fn a_short_control_dir_is_accepted() {
    assert!(target("/tmp/hr-ctl.AbCdEf").check_control_path().is_ok());
    assert!(target("/var/lib/dirigent/ssh").check_control_path().is_ok());
}

#[test]
fn the_ci_runner_directory_is_refused_with_length_and_advice() {
    let long = "/home/runner/work/_temp/hermes-remote.iZoTQk/control";
    let Err(HermesError::Ssh(message)) = target(long).check_control_path() else {
        panic!("a {} byte directory must be refused", long.len());
    };
    assert!(message.contains(long), "{message}");
    assert!(message.contains(&(long.len() + 58).to_string()), "the path length is named: {message}");
    assert!(message.contains("107"), "the limit is named: {message}");
    assert!(message.contains("shorter") || message.contains("at most"), "{message}");
}

#[cfg(target_os = "linux")]
#[test]
fn the_limit_is_exact() {
    // The socket path is `<dir>/` + 40 + `.` + 16 = dir + 58 bytes and must stay below 108 (Linux).
    let fits = format!("/{}", "d".repeat(49)); // 50 + 58 = 108 is too long on Linux; 49 + 58 = 107 fits.
    assert!(target(&fits[..49]).check_control_path().is_ok());
    assert!(target(&fits).check_control_path().is_err());
}
