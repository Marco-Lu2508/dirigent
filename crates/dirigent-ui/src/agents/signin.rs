//! Sign-in panel logic: the rows an agent offers for signing in, the remote-host banner check and the API-key form.
//! Pure logic, tested natively. The API key value lives only in [`ApiKeyForm`] until it is saved; after that only the
//! variable's name is kept.

use std::collections::BTreeMap;

use dirigent_protocol::api::{AuthenticateRequest, LoginStartRequest, UpdateAgentRequest};
use dirigent_types::{AgentId, AuthInfo, AuthMethodView, LoginKind, LoginOption};
use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::agents::api;
use crate::agents::console::{SignInConsole, safe_link};
use crate::app::Ctx;

/// One row of the sign-in panel, in display order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SignInRow {
    /// A method the agent announced over ACP.
    Announced {
        /// Sent to ACP `authenticate`.
        method_id: String,
        /// Label.
        name: String,
        /// Runs in a terminal instead of through `authenticate`.
        terminal: bool,
    },
    /// A terminal flow the catalog declares.
    Declared {
        /// Sent as `LoginStartRequest::option_id`.
        option_id: String,
        /// Label.
        label: String,
        /// Disabled until the full-screen terminal exists (ENG-06).
        disabled: bool,
    },
    /// An API key in an environment variable.
    ApiKey {
        /// The variable the key is stored under.
        name: String,
    },
    /// The agent's documentation page.
    Docs {
        /// The page.
        url: String,
    },
}

/// Builds the sign-in rows in display order: announced methods, declared terminal flows, the API key option, then the
/// docs link.
#[must_use]
pub fn sign_in_rows(info: &AuthInfo) -> Vec<SignInRow> {
    let mut rows: Vec<SignInRow> = info.methods.iter().map(announced_row).collect();
    rows.extend(info.login.iter().filter_map(declared_row));
    rows.extend(info.login.iter().filter_map(api_key_row));
    rows.extend(info.login.iter().filter_map(docs_row));
    rows
}

fn announced_row(method: &AuthMethodView) -> SignInRow {
    SignInRow::Announced {
        method_id: method.id.clone(),
        name: method.name.clone(),
        terminal: method.terminal,
    }
}

fn declared_row(option: &LoginOption) -> Option<SignInRow> {
    matches!(option.kind, LoginKind::AcpTerminal | LoginKind::Terminal).then(|| SignInRow::Declared {
        option_id: option.id.clone(),
        label: option.label.clone(),
        disabled: option.tui,
    })
}

fn api_key_row(option: &LoginOption) -> Option<SignInRow> {
    match &option.kind {
        LoginKind::Env { name } => Some(SignInRow::ApiKey { name: name.clone() }),
        _ => None,
    }
}

fn docs_row(option: &LoginOption) -> Option<SignInRow> {
    match &option.kind {
        LoginKind::Docs { url } => Some(SignInRow::Docs { url: url.clone() }),
        _ => None,
    }
}

/// Whether the page host is remote, so the panel shows the banner that sign-in codes travel over the network.
/// Loopback names (`localhost`, `127.0.0.0/8`, `::1`) are not remote.
#[must_use]
pub fn is_remote(host: &str) -> bool {
    let bare = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let loopback_v4 = bare.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_loopback());
    let loopback_v6 = bare.parse::<std::net::Ipv6Addr>().is_ok_and(|ip| ip.is_loopback());
    !(bare == "localhost" || loopback_v4 || loopback_v6)
}

/// The write-only API key field and the names of the keys already saved on the server.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ApiKeyForm {
    /// The key being typed. Cleared by [`ApiKeyForm::save`].
    pub value: String,
    /// Names of the secret variables the server holds for this agent. Values never come back.
    pub secret_names: Vec<String>,
}

impl ApiKeyForm {
    /// Takes the typed value for the `secrets` field of the update request and clears the field. The variable name is
    /// recorded in `secret_names`. Returns `None` when nothing was typed or `name` is empty.
    pub fn save(&mut self, name: &str) -> Option<BTreeMap<String, String>> {
        let value = std::mem::take(&mut self.value);
        if value.is_empty() || name.is_empty() {
            return None;
        }
        if !self.secret_names.iter().any(|known| known == name) {
            self.secret_names.push(name.to_owned());
        }
        Some(BTreeMap::from([(name.to_owned(), value)]))
    }
}

/// The sign-in panel of one agent: the remote-host banner, the rows, the API key form and the console of a terminal
/// sign-in started from it. The key value is cleared as soon as it is sent.
#[component]
pub fn SignInPanel(ctx: Ctx, agent_id: AgentId) -> impl IntoView {
    let info = RwSignal::new(None::<AuthInfo>);
    let login = RwSignal::new(None::<String>);
    let form = RwSignal::new(ApiKeyForm::default());
    let key_name = RwSignal::new(String::new());
    let host = web_sys::window().and_then(|w| w.location().hostname().ok()).unwrap_or_default();
    let remote = is_remote(&host);

    {
        let agent_id = agent_id.clone();
        spawn_local(async move {
            let csrf = ctx.csrf.get_untracked();
            match api::auth_info(&csrf, agent_id).await {
                Ok(found) => info.set(Some(found)),
                Err(err) => ctx.error.set(Some(err.message)),
            }
        });
    }

    let save_key = {
        let agent_id = agent_id.clone();
        move |_| {
            let name = key_name.get_untracked();
            let mut taken = None;
            form.update(|f| taken = f.save(&name));
            let Some(secrets) = taken else { return };
            let csrf = ctx.csrf.get_untracked();
            let request = UpdateAgentRequest {
                agent_id: agent_id.clone(),
                name: None,
                enabled: None,
                args: None,
                env: None,
                secrets: Some(secrets),
                source_preference: None,
                method: None,
            };
            spawn_local(async move {
                if let Err(err) = api::update_agent(&csrf, &request).await {
                    ctx.error.set(Some(err.message));
                }
            });
        }
    };

    let rows = move || info.get().map_or_else(Vec::new, |found| sign_in_rows(&found));
    view! {
        <section class="signin" aria-label="Sign in">
            <Show when=move || remote>
                <p role="status" class="banner banner-warn">
                    "This page is served from a remote host. Sign-in codes travel over the network."
                </p>
            </Show>
            <ul class="signin-rows">
                {move || {
                    rows()
                        .into_iter()
                        .map(|row| render_row(row, agent_id.clone(), ctx, login))
                        .collect_view()
                }}
            </ul>
            <div class="signin-key">
                <label>
                    "Key variable "
                    <input type="text" on:input=move |ev| key_name.set(event_target_value(&ev)) />
                </label>
                <label>
                    "API key "
                    <input
                        type="password"
                        autocomplete="off"
                        prop:value=move || form.with(|f| f.value.clone())
                        on:input=move |ev| form.update(|f| f.value = event_target_value(&ev))
                    />
                </label>
                <button type="button" on:click=save_key>"Save key"</button>
            </div>
            {move || login.get().map(|id| view! { <SignInConsole ctx=ctx login_id=id /> })}
        </section>
    }
}

/// One sign-in row as a list item. Disabled rows carry the reason; docs links pass through [`safe_link`].
fn render_row(row: SignInRow, agent_id: AgentId, ctx: Ctx, login: RwSignal<Option<String>>) -> impl IntoView {
    match row {
        SignInRow::Announced { method_id, name, terminal } => view! {
            <li>
                <button type="button" disabled=terminal on:click=move |_| {
                    let csrf = ctx.csrf.get_untracked();
                    let request = AuthenticateRequest { agent_id: agent_id.clone(), method_id: method_id.clone() };
                    spawn_local(async move {
                        if let Err(err) = api::authenticate(&csrf, &request).await {
                            ctx.error.set(Some(err.message));
                        }
                    });
                }>{name}</button>
            </li>
        }
        .into_any(),
        SignInRow::Declared { option_id, label, disabled } => view! {
            <li>
                <button type="button" disabled=disabled on:click=move |_| {
                    let csrf = ctx.csrf.get_untracked();
                    let request = LoginStartRequest { agent_id: agent_id.clone(), option_id: option_id.clone() };
                    spawn_local(async move {
                        match api::login_start(&csrf, &request).await {
                            Ok(started) => login.set(Some(started.login_id)),
                            Err(err) => ctx.error.set(Some(err.message)),
                        }
                    });
                }>{label}</button>
            </li>
        }
        .into_any(),
        SignInRow::ApiKey { name } => view! { <li>{format!("API key in {name}")}</li> }.into_any(),
        SignInRow::Docs { url } => match safe_link(&url) {
            Some(href) => view! {
                <li><a href=href rel="noopener noreferrer" target="_blank">"Documentation"</a></li>
            }
            .into_any(),
            None => ().into_any(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dirigent_types::AuthState;

    fn option(id: &str, kind: LoginKind, tui: bool) -> LoginOption {
        LoginOption { id: id.into(), label: id.into(), kind, description: None, tui }
    }

    fn info() -> AuthInfo {
        AuthInfo {
            state: AuthState::Unauthenticated,
            methods: vec![AuthMethodView {
                id: "oauth".into(),
                name: "Browser".into(),
                description: None,
                terminal: false,
            }],
            login: vec![
                option("docs", LoginKind::Docs { url: "https://example.test/docs".into() }, false),
                option("key", LoginKind::Env { name: "FAKE_API_KEY".into() }, false),
                option("tui", LoginKind::Terminal, true),
                option("term", LoginKind::AcpTerminal, false),
            ],
            can_logout: false,
        }
    }

    #[test]
    fn rows_are_announced_declared_api_key_docs() {
        let rows = sign_in_rows(&info());
        let kinds: Vec<&str> = rows
            .iter()
            .map(|row| match row {
                SignInRow::Announced { .. } => "announced",
                SignInRow::Declared { .. } => "declared",
                SignInRow::ApiKey { .. } => "api_key",
                SignInRow::Docs { .. } => "docs",
            })
            .collect();
        assert_eq!(kinds, ["announced", "declared", "declared", "api_key", "docs"]);
    }

    #[test]
    fn tui_flow_is_disabled() {
        let rows = sign_in_rows(&info());
        let tui = rows
            .iter()
            .find(|row| matches!(row, SignInRow::Declared { option_id, .. } if option_id == "tui"))
            .expect("tui row");
        assert!(matches!(tui, SignInRow::Declared { disabled: true, .. }));
    }

    #[test]
    fn remote_check_treats_loopback_as_local() {
        assert!(!is_remote("localhost"));
        assert!(!is_remote("127.0.0.1"));
        assert!(!is_remote("[::1]"));
        assert!(is_remote("agents.example.com"));
        assert!(is_remote("10.0.0.5"));
    }

    #[test]
    fn saving_a_key_clears_the_field_and_keeps_only_its_name() {
        let mut form = ApiKeyForm { value: "not-a-real-key".into(), secret_names: vec![] };
        let secrets = form.save("FAKE_API_KEY").expect("secrets");
        assert_eq!(secrets.get("FAKE_API_KEY").map(String::as_str), Some("not-a-real-key"));
        assert!(form.value.is_empty(), "the typed value must not stay in state");
        assert_eq!(form.secret_names, ["FAKE_API_KEY"]);
        assert!(!format!("{form:?}").contains("not-a-real-key"));
    }

    #[test]
    fn empty_key_saves_nothing() {
        let mut form = ApiKeyForm::default();
        assert!(form.save("FAKE_API_KEY").is_none());
        assert_eq!(form.secret_names, Vec::<String>::new());
    }
}
