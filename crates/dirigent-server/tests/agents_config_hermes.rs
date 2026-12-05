//! The `protocol = "hermes"` entries of the agents file (HM-H5).
#![allow(clippy::expect_used, clippy::unwrap_used, missing_docs)]

use std::ffi::OsString;
use std::path::PathBuf;

use dirigent_drivers::hermes::{ProfileFilter, SshTarget, Transport};
use dirigent_server::agents_config::{build_hermes_drivers, parse_agents, parse_hermes_agents};
use dirigent_types::AgentProtocol;

const FULL: &str = r#"
[[agent]]
id = "echo"
name = "Echo"
protocol = "acp"
command = "/bin/echo"

[[agent]]
id = "hermes"
protocol = "hermes"
program = "/nonexistent/hermes/bin/hermes"
home = "/srv/hermes"
profiles = ["default", "coder"]
warm_spare = true

[[agent]]
id = "remote"
protocol = "hermes"
profiles = "all"
[agent.remote]
ssh = "dirigent@hermes.example.org"
program = "/home/dirigent/.local/bin/hermes"
known_hosts = "/var/lib/dirigent/known_hosts"
control_dir = "/var/lib/dirigent/ssh"
"#;

#[test]
fn hermes_entries_are_parsed_and_kept_out_of_the_acp_list() {
    assert_eq!(parse_agents(FULL).unwrap().len(), 1, "only the acp entry");
    let specs = parse_hermes_agents(FULL).unwrap();
    assert_eq!(specs.len(), 2);
    let local = &specs[0].config;
    assert_eq!(local.program, "/nonexistent/hermes/bin/hermes");
    assert_eq!(local.home, Some(PathBuf::from("/srv/hermes")));
    assert_eq!(local.profiles, ProfileFilter::Only(vec!["default".into(), "coder".into()]));
    assert!(local.warm_spare && local.transport == Transport::Local);
    let remote = &specs[1].config;
    assert_eq!(remote.profiles, ProfileFilter::All);
    assert_eq!(remote.program, "hermes", "the program defaults to `hermes`");
    assert_eq!(
        remote.transport,
        Transport::Ssh(SshTarget {
            destination: "dirigent@hermes.example.org".into(),
            program: "/home/dirigent/.local/bin/hermes".into(),
            known_hosts: "/var/lib/dirigent/known_hosts".into(),
            control_dir: "/var/lib/dirigent/ssh".into(),
        })
    );
}

#[test]
fn invalid_hermes_entries_are_refused() {
    let cases = [
        ("profiles = \"some\"", "profiles word"),
        (
            "container = \"c\"\n[agent.remote]\nssh = \"h\"\nknown_hosts = \"k\"\ncontrol_dir = \"d\"",
            "both transports",
        ),
        ("surprise = 1", "unknown key"),
        ("program = \" \"", "empty program"),
    ];
    for (extra, why) in cases {
        let text = format!("[[agent]]\nid = \"h\"\nprotocol = \"hermes\"\n{extra}\n");
        assert!(parse_hermes_agents(&text).is_err(), "{why} must be refused");
    }
    let acp_with_home =
        "[[agent]]\nid = \"x\"\nname = \"X\"\nprotocol = \"acp\"\ncommand = \"c\"\nhome = \"/h\"\n";
    assert!(parse_agents(acp_with_home).is_err(), "Hermes keys on an acp entry are refused");
    let twice = "[[agent]]\nid = \"h\"\nprotocol = \"hermes\"\n[[agent]]\nid = \"h\"\nname = \"X\"\nprotocol = \"acp\"\ncommand = \"c\"\n";
    assert!(parse_agents(twice).is_err(), "ids are unique across protocols");
}

#[test]
fn a_hermes_entry_becomes_one_driver_available_when_its_program_exists() {
    let specs = parse_hermes_agents(FULL).unwrap();
    let path: OsString = "/nonexistent-dir".into();
    let drivers = build_hermes_drivers(&specs[..1], Some(path.as_os_str()));
    assert_eq!(drivers.len(), 1);
    let info = drivers[0].info();
    assert_eq!((info.id.as_str(), info.protocol, info.available), ("hermes", AgentProtocol::Hermes, false));
    let remote = build_hermes_drivers(&specs[1..], Some(path.as_os_str()));
    assert!(
        remote[0].info().available,
        "a remote Hermes cannot be checked locally and is listed as available"
    );
}

#[test]
fn a_control_dir_too_long_for_a_unix_socket_is_refused_at_configuration_time() {
    let text = |dir: &str| {
        format!(
            "[[agent]]\nid = \"r\"\nprotocol = \"hermes\"\n[agent.remote]\nssh = \"h\"\nknown_hosts = \"k\"\ncontrol_dir = \"{dir}\"\n"
        )
    };
    let long = "/home/runner/work/_temp/hermes-remote.iZoTQk/control";
    let error =
        parse_hermes_agents(&text(long)).expect_err("a path of this length cannot hold a socket").to_string();
    assert!(error.contains("agent `r`") && error.contains(long) && error.contains("too long"), "{error}");
    assert!(parse_hermes_agents(&text("/var/lib/dirigent/ssh")).is_ok());
}
