//! `bollard` implementation of [`Engine`]. Compiled only with the `sandbox` cargo feature.

use std::collections::HashMap;

use bollard::models::{ContainerCreateBody, HostConfig};
use bollard::query_parameters::{
    CreateContainerOptionsBuilder, ListContainersOptionsBuilder, RemoveContainerOptionsBuilder,
    StartContainerOptionsBuilder, StopContainerOptionsBuilder,
};
use bollard::{API_DEFAULT_VERSION, Docker};
use futures::future::BoxFuture;

use super::super::SandboxError;
use super::super::config::{ContainerSpec, Endpoint};
use super::{ContainerState, Engine, ExecSpec, ExecStream, Listed, bollard_exec};

/// Seconds the client waits for the engine before it gives up.
const ENGINE_TIMEOUT_SECS: u64 = 120;

/// The Docker Engine API through `bollard`. Works with Docker and rootless Podman sockets and with TCP engines.
#[derive(Clone)]
pub struct BollardEngine {
    docker: Docker,
}

impl BollardEngine {
    /// Connects to a validated endpoint. Only connects the client; it does not contact the engine.
    pub fn connect(endpoint: &Endpoint) -> Result<Self, SandboxError> {
        let docker = match endpoint {
            Endpoint::Unix(path) => {
                let p = path.to_string_lossy();
                Docker::connect_with_socket(&p, ENGINE_TIMEOUT_SECS, API_DEFAULT_VERSION)
            }
            Endpoint::Tcp { addr, tls: Some(t) } => Docker::connect_with_ssl(
                &format!("tcp://{addr}"),
                &t.key,
                &t.cert,
                &t.ca,
                ENGINE_TIMEOUT_SECS,
                API_DEFAULT_VERSION,
            ),
            Endpoint::Tcp { addr, tls: None } => {
                Docker::connect_with_http(&format!("tcp://{addr}"), ENGINE_TIMEOUT_SECS, API_DEFAULT_VERSION)
            }
            Endpoint::Ssh(_) => {
                return Err(SandboxError::Unsupported(
                    "ssh endpoints need a transport this build lacks".to_owned(),
                ));
            }
        };
        docker.map(|docker| Self { docker }).map_err(|e| SandboxError::Engine(e.to_string()))
    }
}

pub(super) fn engine_err(e: &bollard::errors::Error) -> SandboxError {
    SandboxError::Engine(e.to_string())
}

/// Maps the spec to the Engine API body. Pure.
fn body_of(spec: &ContainerSpec) -> ContainerCreateBody {
    let host = HostConfig {
        binds: Some(spec.binds.clone()),
        cap_drop: Some(spec.cap_drop.clone()),
        security_opt: Some(spec.security_opt.clone()),
        readonly_rootfs: Some(spec.read_only),
        tmpfs: Some(spec.tmpfs.iter().map(|t| (t.clone(), String::new())).collect()),
        network_mode: Some(spec.network.clone()),
        memory: Some(spec.memory_bytes),
        nano_cpus: Some(spec.nano_cpus),
        pids_limit: Some(spec.pids_limit),
        userns_mode: spec.userns.clone(),
        privileged: Some(spec.privileged),
        init: Some(spec.init),
        ..Default::default()
    };
    ContainerCreateBody {
        image: Some(spec.image.clone()),
        cmd: Some(spec.cmd.clone()),
        working_dir: Some(spec.workdir.clone()),
        labels: Some(spec.labels.clone().into_iter().collect::<HashMap<_, _>>()),
        host_config: Some(host),
        ..Default::default()
    }
}

impl Engine for BollardEngine {
    fn list(&self, instance: &str) -> BoxFuture<'_, Result<Vec<Listed>, SandboxError>> {
        let filter = format!("dirigent.instance={instance}");
        Box::pin(async move {
            let mut filters = HashMap::new();
            filters.insert("label".to_owned(), vec![filter]);
            let opts = ListContainersOptionsBuilder::default().all(true).filters(&filters).build();
            let found = self.docker.list_containers(Some(opts)).await.map_err(|e| engine_err(&e))?;
            Ok(found
                .into_iter()
                .filter_map(|c| {
                    let name = c.names?.into_iter().next()?.trim_start_matches('/').to_owned();
                    let workspace = c.labels?.get("dirigent.workspace")?.clone();
                    let state = match c.state.map(|s| s.to_string()).as_deref() {
                        Some("running") => ContainerState::Running,
                        Some("created") => ContainerState::Created,
                        _ => ContainerState::Exited,
                    };
                    Some(Listed { name, workspace, state })
                })
                .collect())
        })
    }

    fn create(&self, spec: ContainerSpec) -> BoxFuture<'_, Result<(), SandboxError>> {
        Box::pin(async move {
            let opts = CreateContainerOptionsBuilder::default().name(&spec.name).build();
            self.docker
                .create_container(Some(opts), body_of(&spec))
                .await
                .map(|_| ())
                .map_err(|e| SandboxError::Create { stderr: e.to_string() })
        })
    }

    fn start(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let opts = StartContainerOptionsBuilder::default().build();
            self.docker.start_container(&name, Some(opts)).await.map(|_| ()).map_err(|e| engine_err(&e))
        })
    }

    fn stop(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let opts = StopContainerOptionsBuilder::default().t(5).build();
            self.docker.stop_container(&name, Some(opts)).await.map(|_| ()).map_err(|e| engine_err(&e))
        })
    }

    fn remove(&self, name: &str) -> BoxFuture<'_, Result<(), SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move {
            let opts = RemoveContainerOptionsBuilder::default().force(true).build();
            self.docker.remove_container(&name, Some(opts)).await.map_err(|e| engine_err(&e))
        })
    }

    /// `exec -i -w <cwd> -e NAME=value ... <container> <program> <args>`: one exec per session, no terminal.
    /// Environment values are sent to the engine and never logged or put into errors.
    fn exec(&self, name: &str, spec: ExecSpec) -> BoxFuture<'_, Result<ExecStream, SandboxError>> {
        let name = name.to_owned();
        Box::pin(async move { bollard_exec::start(&self.docker, &name, spec).await })
    }
}
