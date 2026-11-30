//! Acceptance 1: viewer commands for local, SSH and Docker transports match golden values; no HERMES_* leaks.

mod support;

use std::path::PathBuf;

use dirigent_hermes::{
    HermesInstanceConfig, ProfileFilter, SshTarget, Transport, ssh_options, viewer_command,
};

fn config(transport: Transport, home: Option<&str>) -> HermesInstanceConfig {
    HermesInstanceConfig {
        id: "hermes".to_owned(),
        program: "hermes".to_owned(),
        home: home.map(PathBuf::from),
        profiles: ProfileFilter::All,
        transport,
        warm_spare: false,
    }
}

fn ssh_target() -> SshTarget {
    SshTarget {
        destination: "dirigent@hermes.example.org".to_owned(),
        program: "/home/dirigent/.local/bin/hermes".to_owned(),
        known_hosts: PathBuf::from("/data/ssh/known_hosts"),
        control_dir: PathBuf::from("/data/ssh"),
    }
}

#[test]
fn local_without_home_passes_profile_and_removes_hermes_vars() {
    let command = viewer_command(&config(Transport::Local, None), "coder");
    assert_eq!(command.program, "hermes");
    assert_eq!(command.args, ["-p", "coder", "acp"]);
    assert_eq!(command.env, Vec::<(String, String)>::new(), "no HERMES_HOME unless configured");
    assert_eq!(command.env_remove_prefixes, ["HERMES_"]);
}

#[test]
fn local_with_home_sets_hermes_home_only() {
    let command = viewer_command(&config(Transport::Local, Some("/srv/hermes")), "default");
    assert_eq!(command.args, ["-p", "default", "acp"]);
    assert_eq!(command.env, [("HERMES_HOME".to_owned(), "/srv/hermes".to_owned())]);
    assert_eq!(command.env_remove_prefixes, ["HERMES_"]);
}

#[test]
fn ssh_matches_golden_argv() {
    let command = viewer_command(&config(Transport::Ssh(ssh_target()), None), "coder");
    assert_eq!(command.program, "ssh");
    let expected = [
        "-T",
        "-o",
        "BatchMode=yes",
        "-o",
        "StrictHostKeyChecking=yes",
        "-o",
        "UserKnownHostsFile=/data/ssh/known_hosts",
        "-o",
        "ControlMaster=auto",
        "-o",
        "ControlPath=/data/ssh/%C",
        "-o",
        "ControlPersist=60",
        "--",
        "dirigent@hermes.example.org",
        "/home/dirigent/.local/bin/hermes -p coder acp",
    ];
    assert_eq!(command.args, expected);
    assert_eq!(command.env, Vec::<(String, String)>::new());
    assert_eq!(command.env_remove_prefixes, ["HERMES_"]);
}

#[test]
fn ssh_with_home_puts_hermes_home_in_the_remote_command() {
    let command = viewer_command(&config(Transport::Ssh(ssh_target()), Some("/srv/hermes")), "coder");
    assert_eq!(
        command.args.last().map(String::as_str),
        Some("env HERMES_HOME=/srv/hermes /home/dirigent/.local/bin/hermes -p coder acp")
    );
    assert_eq!(
        command.env,
        Vec::<(String, String)>::new(),
        "the variable must reach the remote process, not the local ssh"
    );
}

#[test]
fn ssh_quotes_profile_names_with_spaces() {
    let command = viewer_command(&config(Transport::Ssh(ssh_target()), None), "my profile");
    assert_eq!(
        command.args.last().map(String::as_str),
        Some("/home/dirigent/.local/bin/hermes -p 'my profile' acp")
    );
}

#[test]
fn docker_uses_exec_without_tty() {
    let command = viewer_command(&config(Transport::Docker { container: "box".to_owned() }, None), "coder");
    assert_eq!(command.program, "docker");
    assert_eq!(command.args, ["exec", "-i", "box", "hermes", "-p", "coder", "acp"]);
    assert!(!command.args.iter().any(|arg| arg == "-t"));
    assert_eq!(command.env_remove_prefixes, ["HERMES_"]);
}

#[test]
fn docker_with_home_passes_hermes_home_into_the_container() {
    let command = viewer_command(
        &config(Transport::Docker { container: "box".to_owned() }, Some("/srv/hermes")),
        "coder",
    );
    assert_eq!(
        command.args,
        ["exec", "-i", "-e", "HERMES_HOME=/srv/hermes", "box", "hermes", "-p", "coder", "acp"]
    );
    assert_eq!(command.env, Vec::<(String, String)>::new());
}

#[test]
fn ssh_options_are_keys_only_and_strict() {
    let options = ssh_options(&ssh_target());
    assert!(options.iter().any(|option| option == "BatchMode=yes"));
    assert!(options.iter().any(|option| option == "StrictHostKeyChecking=yes"));
    assert!(!options.iter().any(|option| option.contains("PasswordAuthentication")));
}
