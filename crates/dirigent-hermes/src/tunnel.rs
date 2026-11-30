//! SSH port forward to a remote gateway (`ssh -O forward`), used for remote instances only.

use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener};
use std::process::Stdio;

use crate::config::SshTarget;
use crate::error::HermesError;
use crate::transport::ssh_options;

/// A forward of `127.0.0.1:<local>` to the remote gateway's loopback port, carried by the instance's `ControlMaster`.
#[derive(Debug)]
pub struct Tunnel {
    local: SocketAddr,
}

impl Tunnel {
    /// Opens the forward. The local port is picked free by binding port 0 and releasing it; the race with another
    /// process taking it is accepted and surfaces as a failed `ssh -O forward`.
    pub async fn open(target: &SshTarget, remote_port: u16) -> Result<Self, HermesError> {
        let local = free_local_port()?;
        let argv = forward_args(target, local.port(), remote_port);
        let mut process = tokio::process::Command::new("ssh");
        process.args(&argv).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
        let status = process
            .status()
            .await
            .map_err(|error| HermesError::Ssh(format!("could not run ssh: {error}")))?;
        if !status.success() {
            return Err(HermesError::Ssh(format!(
                "ssh -O forward exited with {}",
                status.code().unwrap_or(-1)
            )));
        }
        Ok(Self { local })
    }

    /// Local address that reaches the remote gateway.
    #[must_use]
    pub fn local_addr(&self) -> SocketAddr {
        self.local
    }
}

/// The `-L` argument for a loopback forward.
#[must_use]
pub fn forward_spec(local_port: u16, remote_port: u16) -> String {
    format!("127.0.0.1:{local_port}:127.0.0.1:{remote_port}")
}

/// Arguments of `ssh … -O forward -L …` for an instance's `ControlMaster`.
#[must_use]
pub fn forward_args(target: &SshTarget, local_port: u16, remote_port: u16) -> Vec<String> {
    let mut argv = ssh_options(target);
    argv.extend([
        "-O".to_owned(),
        "forward".to_owned(),
        "-L".to_owned(),
        forward_spec(local_port, remote_port),
    ]);
    argv.push("--".to_owned());
    argv.push(target.destination.clone());
    argv
}

fn free_local_port() -> Result<SocketAddr, HermesError> {
    let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))?;
    Ok(listener.local_addr()?)
}
