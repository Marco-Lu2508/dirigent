//! What the catalog entry declares, shaped for the UI: install methods runnable here, and sign-in options.

use dirigent_types::catalog::{
    AgentSpec, AuthMethodView, ChecksumBy, ChecksumState, InstallMethod, InstallSpec, LoginKind, LoginOption,
    MethodView,
};

/// The install methods of `spec` that can run on `platform`, in the entry's order.
pub(super) fn methods(spec: &AgentSpec, platform: &str) -> Vec<MethodView> {
    spec.install
        .iter()
        .filter_map(|install| match install {
            InstallSpec::Binary(b) => {
                let target = b.targets.get(platform)?;
                let checksum = match (&target.sha256, b.checksum_by) {
                    (None, _) => ChecksumState::None,
                    (Some(_), ChecksumBy::Publisher) => ChecksumState::Publisher,
                    (Some(_), ChecksumBy::Maintainer) => ChecksumState::Maintainer,
                };
                Some(MethodView {
                    method: InstallMethod::Binary,
                    version: Some(b.version.clone()),
                    size_bytes: None,
                    checksum,
                    // A binary without a published checksum demands the same confirmation as npm/script:
                    // the executable text (clients may also echo the agent id, which the server accepts).
                    confirm: target.sha256.is_none().then(|| crate::confirm::binary_text(&target.url)),
                })
            }
            InstallSpec::Npm(npm) => Some(MethodView {
                method: InstallMethod::Npm,
                version: Some(npm.version.clone()),
                size_bytes: None,
                checksum: if npm.integrity.is_some() {
                    ChecksumState::Publisher
                } else {
                    ChecksumState::None
                },
                confirm: npm.confirm.clone(),
            }),
            InstallSpec::Uv(uv) => Some(MethodView {
                method: InstallMethod::Uv,
                version: Some(uv.version.clone()),
                size_bytes: None,
                checksum: ChecksumState::Publisher,
                confirm: None,
            }),
            InstallSpec::Script(script) => Some(MethodView {
                method: InstallMethod::Script,
                version: None,
                size_bytes: None,
                checksum: if script.sha256.is_some() {
                    ChecksumState::Publisher
                } else {
                    ChecksumState::None
                },
                confirm: (script.sha256.is_none() || script.confirm.is_some())
                    .then(|| crate::confirm::script_text(script)),
            }),
        })
        .collect()
}

/// Every way to sign in, in order: the methods the agent announced, the terminal flows the entry declares, the
/// environment variables it reads, then the documentation. The list is never empty.
#[must_use]
pub fn login_options(spec: &AgentSpec, announced: &[AuthMethodView]) -> Vec<LoginOption> {
    // Announced methods come first, as the agent named them.
    let mut options: Vec<LoginOption> = announced
        .iter()
        .map(|m| LoginOption {
            id: m.id.clone(),
            label: m.name.clone(),
            kind: if m.terminal { LoginKind::AcpTerminal } else { LoginKind::AcpAgent },
            description: m.description.clone(),
            tui: false,
        })
        .collect();
    options.extend(spec.auth.terminal.iter().map(|flow| LoginOption {
        id: flow.id.clone(),
        label: flow.label.clone(),
        kind: LoginKind::Terminal,
        description: None,
        tui: flow.tui,
    }));
    options.extend(spec.auth.env.iter().map(|name| LoginOption {
        id: format!("env:{name}"),
        label: format!("Set {name}"),
        kind: LoginKind::Env { name: name.clone() },
        description: None,
        tui: false,
    }));
    let url = spec.auth.docs.clone().unwrap_or_else(|| spec.links.docs.clone());
    options.push(LoginOption {
        id: "docs".to_owned(),
        label: "Documentation".to_owned(),
        kind: LoginKind::Docs { url },
        description: None,
        tui: false,
    });
    options
}
