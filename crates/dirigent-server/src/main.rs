//! `dirigent`: run the Dirigent server, check its health, or rotate the access token.

use std::io::Write;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::{Arc, Mutex};

use anyhow::Context;
use clap::{Args, Parser, Subcommand};
use dirigent_redact::SecretSet;
use dirigent_server::agents_config::{
    FAKE_AGENT_BINARY, build_hermes_drivers, build_prime_drivers, catalog_spec, load_agents,
    load_hermes_agents, load_prime_agents,
};
use dirigent_server::app::{AppState, build_app};
use dirigent_server::catalog::CatalogOptions;
use dirigent_server::cli::agents::{AgentsArgs, run_cli};
use dirigent_server::cli::{healthcheck, rotate_token};
use dirigent_server::config::ServerConfig;
use dirigent_server::logs::{FileSink, LogHandles, LogLayer};
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;
use tracing_subscriber::prelude::*;

/// Command-line options. Without a subcommand the server runs with these options.
#[derive(Debug, Parser)]
#[command(name = "dirigent", version, about = "Conduct every AI coding agent from one fast workspace")]
struct Cli {
    /// Server options, used when no subcommand is given.
    #[command(flatten)]
    serve: ServeArgs,
    /// Operator subcommand.
    #[command(subcommand)]
    command: Option<Command>,
}

/// Options of the server. Each flag can also come from the environment.
#[derive(Debug, Args)]
#[allow(clippy::struct_excessive_bools)]
struct ServeArgs {
    /// Address to listen on.
    #[arg(long, env = "DIRIGENT_LISTEN", default_value = "127.0.0.1:3080")]
    listen: SocketAddr,
    /// Directory for the database and other durable state.
    #[arg(long, env = "DIRIGENT_DATA_DIR", default_value = "./data")]
    data_dir: PathBuf,
    /// Access token for pairing. When unset, one is generated on first start and printed once.
    #[arg(long, env = "DIRIGENT_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Mark the session cookie `Secure`. This is already the default; the flag is kept for explicitness.
    #[arg(long, env = "DIRIGENT_SECURE_COOKIES")]
    secure_cookies: bool,
    /// Loopback-development exception only: drop the cookie's `Secure` attribute without TLS.
    /// `DIRIGENT_ALLOW_INSECURE_COOKIE=1` is honored only on a loopback listen address and ignored (with a
    /// warning) everywhere else.
    #[arg(long, env = "DIRIGENT_ALLOW_INSECURE_COOKIE", default_value_t = false, action = clap::ArgAction::Set, value_parser = clap::builder::BoolishValueParser::new())]
    allow_insecure_cookie: bool,
    /// Run new catalog ACP sessions in a sandbox container by default whenever a sandbox endpoint is
    /// configured. `DIRIGENT_SANDBOX_DEFAULT=0` is the documented opt-out; without a reachable endpoint a
    /// defaulted session runs on the host with a loud warning and a notice in its transcript.
    #[arg(long, env = "DIRIGENT_SANDBOX_DEFAULT", default_value_t = true, action = clap::ArgAction::Set, value_parser = clap::builder::BoolishValueParser::new())]
    sandbox_default: bool,
    /// Take the client address from `X-Forwarded-For` (only behind a trusted proxy).
    #[arg(long, env = "DIRIGENT_TRUST_PROXY")]
    trust_proxy: bool,
    /// Working directory for sessions that do not name one.
    #[arg(long, env = "DIRIGENT_DEFAULT_CWD")]
    default_cwd: Option<PathBuf>,
    /// Agents file (TOML). Without it, `<data_dir>/agents.toml` is used, and the built-in entries when that is absent.
    #[arg(long, env = "DIRIGENT_AGENTS")]
    agents: Option<PathBuf>,
    /// Read and index the other agents' session stores (history). `0` or `false` turns it off.
    #[arg(long, env = "DIRIGENT_HISTORY", default_value_t = true, action = clap::ArgAction::Set, value_parser = clap::builder::BoolishValueParser::new())]
    history: bool,
    /// Read-only directories that offline installs of catalog agents may take artifacts from (a `:`-separated list).
    #[arg(long, env = "DIRIGENT_SEED_DIR", value_delimiter = ':')]
    seed_dir: Vec<PathBuf>,
}

/// Operator subcommands.
#[derive(Debug, Subcommand)]
enum Command {
    /// Run the server (same as no subcommand).
    Serve(ServeArgs),
    /// Check that the server answers `/healthz` on its listen address. Exits 0 when healthy, 1 otherwise.
    Healthcheck {
        /// Address of the server to probe.
        #[arg(long, env = "DIRIGENT_LISTEN", default_value = "127.0.0.1:3080")]
        listen: SocketAddr,
    },
    /// List, check, install, prefetch and sign in the catalog's agents.
    Agents(AgentsArgs),
    /// Token management.
    Token {
        /// Token action.
        #[command(subcommand)]
        action: TokenAction,
    },
}

/// Token actions.
#[derive(Debug, Subcommand)]
enum TokenAction {
    /// Generate a new access token, store its hash and print the token once. All browser sessions are revoked.
    Rotate {
        /// Directory for the database.
        #[arg(long, env = "DIRIGENT_DATA_DIR", default_value = "./data")]
        data_dir: PathBuf,
    },
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(code) => code,
        Err(err) => {
            eprintln!("dirigent: {err:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run() -> anyhow::Result<ExitCode> {
    let cli = Cli::parse();
    match cli.command {
        Some(Command::Healthcheck { listen }) => {
            Ok(if healthcheck(listen).await { ExitCode::SUCCESS } else { ExitCode::FAILURE })
        }
        Some(Command::Agents(args)) => run_cli(args).await.map(ExitCode::from),
        Some(Command::Token { action: TokenAction::Rotate { data_dir } }) => {
            rotate_cmd(&data_dir)?;
            Ok(ExitCode::SUCCESS)
        }
        Some(Command::Serve(args)) => serve(args).await.map(|()| ExitCode::SUCCESS),
        None => serve(cli.serve).await.map(|()| ExitCode::SUCCESS),
    }
}

/// Prints a new access token once and stores its hash.
fn rotate_cmd(data_dir: &Path) -> anyhow::Result<()> {
    std::fs::create_dir_all(data_dir)
        .with_context(|| format!("cannot create data directory {}", data_dir.display()))?;
    let config = ServerConfig::new(data_dir.to_path_buf());
    let store = Store::open(&config.database_path()).context("cannot open the database")?;
    let token = rotate_token(&store).context("cannot rotate the access token")?;
    // The token is the command's only output; it is written to stdout once and never logged.
    let mut out = std::io::stdout().lock();
    writeln!(out, "new access token (shown once, store it safely): {token}")
        .context("cannot print the token")?;
    Ok(())
}

/// Runs the server until it stops.
async fn serve(args: ServeArgs) -> anyhow::Result<()> {
    let mut filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into());
    // tungstenite logs whole WebSocket upgrade requests at TRACE, and those carry single-use Hermes gateway tickets:
    // cap both targets below TRACE whatever RUST_LOG says, so a ticket never reaches a log.
    for directive in ["tungstenite=debug", "tokio_tungstenite=debug"] {
        if let Ok(directive) = directive.parse() {
            filter = filter.add_directive(directive);
        }
    }
    // The same handles feed the log layer (writes) and the app state (the log routes read). The file sink creates its
    // file on the first entry only.
    let file = Arc::new(FileSink::new(args.data_dir.join("logs").join("dirigent.log")));
    let logs = LogHandles { file: Some(Arc::clone(&file)), ..LogHandles::default() };
    // Gap (c): the exact-value set is empty, because dirigent-server does not depend on dirigent-term (ScrubRegistry).
    let log_layer =
        LogLayer::new(Arc::clone(&logs.ring), Arc::clone(&logs.hub), Arc::new(Mutex::new(SecretSet::new())))
            .with_file(file);
    tracing_subscriber::registry().with(filter).with(tracing_subscriber::fmt::layer()).with(log_layer).init();
    std::fs::create_dir_all(&args.data_dir)
        .with_context(|| format!("cannot create data directory {}", args.data_dir.display()))?;

    let mut config = ServerConfig::new(args.data_dir.clone());
    config.listen = args.listen;
    config.access_token = args.token;
    // Secure cookie by default; the explicit insecure exception applies on loopback only (see
    // `secure_cookies_for`). An explicit `--secure-cookies` always wins back.
    let allow_insecure = args.allow_insecure_cookie && !args.secure_cookies;
    if allow_insecure && !config.listen.ip().is_loopback() {
        tracing::warn!(
            listen = %config.listen,
            "DIRIGENT_ALLOW_INSECURE_COOKIE is set but the listen address is not loopback; the exception is ignored and cookies stay Secure"
        );
    }
    config.secure_cookies = dirigent_server::config::secure_cookies_for(config.listen, allow_insecure);
    config.sandbox_default = args.sandbox_default;
    config.trust_proxy = args.trust_proxy;
    config.history_enabled = args.history;
    config.seed_dirs = args.seed_dir;
    if let Some(cwd) = args.default_cwd {
        config.default_cwd = cwd;
    }

    let store = Store::open(&config.database_path()).context("cannot open the database")?;
    if let Some(token) = ensure_access_token(&store, &config).context("cannot set up the access token")? {
        // The generated token is printed once to stdout (never through `tracing`, so no log sink, ring or
        // journal line ever holds it — in particular no `?token=` URL). The log line carries only its
        // fingerprint, which identifies the credential without revealing it.
        let fingerprint = &dirigent_server::auth::sha256_hex(&token)[..12];
        let mut out = std::io::stdout().lock();
        let _ = writeln!(
            out,
            "no access token configured: generated one (fingerprint {fingerprint}): {token} — pair with it once, then rotate if it was exposed"
        );
        drop(out);
        tracing::warn!(
            token_fingerprint = %fingerprint,
            listen = %config.listen,
            "no access token configured: generated one; it was printed once to stdout, pair with it once"
        );
    }

    let agents_path = args.agents.unwrap_or_else(|| args.data_dir.join("agents.toml"));
    let fake_agent = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(FAKE_AGENT_BINARY)))
        .filter(|path| path.is_file());
    // The catalog lists the built-in agents; the agents file's ACP entries and the demo agent join it read-only.
    let mut file_agents: Vec<_> = load_agents(&agents_path)
        .context("cannot load the agents file")?
        .unwrap_or_default()
        .iter()
        .map(catalog_spec)
        .collect();
    if let Some(demo) = fake_agent.as_deref().filter(|_| !file_agents.iter().any(|a| a.id.as_str() == "demo"))
    {
        file_agents.push(demo_spec(demo));
    }
    let path_var = std::env::var_os("PATH");
    let mut drivers = Vec::new();
    let hermes =
        load_hermes_agents(&agents_path).context("cannot load the Hermes entries of the agents file")?;
    drivers.extend(build_hermes_drivers(&hermes, path_var.as_deref()));
    let primes =
        load_prime_agents(&agents_path).context("cannot load the Prime entries of the agents file")?;
    drivers.extend(build_prime_drivers(&primes, &args.data_dir, path_var.as_deref()));
    tracing::info!(agents = drivers.len(), "agents configured");

    // Capability probes (P4 PB16): a Hermes agent lists its skills with its own command; every other agent answers an
    // empty listing.
    let mut capabilities = dirigent_server::capabilities_registry::CapabilityRegistry::default();
    for spec in &hermes {
        capabilities.insert(
            spec.id.clone(),
            Arc::new(dirigent_drivers::capabilities::CapabilityProbe::hermes(&spec.config)),
        );
    }
    for driver in &drivers {
        capabilities.insert_default(driver.info().id.to_string());
    }

    // Recovery of stranded sessions runs in `AppState::new`, so a rebuilt app recovers them too.
    let listen = config.listen;
    let options = CatalogOptions { file_agents, ..CatalogOptions::default() };
    let state = AppState::new_with_logs(config, store, drivers, options, logs, capabilities);
    // Kept so the terminals can be stopped after the listener has stopped.
    let terminals = Arc::clone(&state.terminals);
    let sched = state.sched.clone();
    let orch = state.orch.clone();
    let desktop = Arc::clone(&state.desktop);
    let app = build_app(state);
    let listener =
        tokio::net::TcpListener::bind(listen).await.with_context(|| format!("cannot listen on {listen}"))?;
    tracing::info!(address = %listen, "dirigent listening");
    if let Some(sched) = &sched {
        sched.start();
    }
    let served = axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(stop_signal())
        .await
        .context("server stopped");
    // Stop the scheduler loop and await it, so no fire runs after the listener has stopped.
    if let Some(sched) = &sched {
        sched.stop().await;
    }
    // Stop the orchestration forwarders and await them.
    if let Some(orch) = &orch {
        orch.stop().await;
    }
    // Stop every terminal's process group, so no shell outlives the server.
    terminals.shutdown_all().await;
    // Stop the virtual desktop: its Xvfb process group must not outlive the server.
    desktop.stop().await;
    served
}

/// Resolves when the server is asked to stop: Ctrl-C, or SIGTERM on Unix.
async fn stop_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let term = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(_) => std::future::pending::<()>().await,
        }
    };
    #[cfg(not(unix))]
    let term = std::future::pending::<()>();
    tokio::select! {
        () = ctrl_c => {}
        () = term => {}
    }
}

/// The demo agent that sits next to the server binary, as a read-only command entry.
fn demo_spec(path: &Path) -> dirigent_types::AgentSpec {
    use dirigent_server::agents_config::AgentSpec;
    catalog_spec(&AgentSpec {
        id: "demo".to_owned(),
        name: "Demo agent".to_owned(),
        command: path.to_string_lossy().into_owned(),
        args: Vec::new(),
        env: Vec::new(),
        description: Some("Scripted test agent; never calls a model.".to_owned()),
    })
}
