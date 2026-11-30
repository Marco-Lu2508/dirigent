//! `dirigent`: run the Dirigent server.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::Context;
use clap::Parser;
use dirigent_server::app::{AppState, build_app};
use dirigent_server::config::ServerConfig;
use dirigent_server::startup::ensure_access_token;
use dirigent_store::Store;

/// Command-line options. Each flag can also come from the environment.
#[derive(Debug, Parser)]
#[command(name = "dirigent", version, about = "Conduct every AI coding agent from one fast workspace")]
struct Args {
    /// Address to listen on.
    #[arg(long, env = "DIRIGENT_LISTEN", default_value = "127.0.0.1:3080")]
    listen: SocketAddr,
    /// Directory for the database and other durable state.
    #[arg(long, env = "DIRIGENT_DATA_DIR", default_value = "./data")]
    data_dir: PathBuf,
    /// Access token for pairing. When unset, one is generated on first start and printed once.
    #[arg(long, env = "DIRIGENT_TOKEN", hide_env_values = true)]
    token: Option<String>,
    /// Mark the session cookie `Secure` (use behind HTTPS).
    #[arg(long, env = "DIRIGENT_SECURE_COOKIES")]
    secure_cookies: bool,
    /// Take the client address from `X-Forwarded-For` (only behind a trusted proxy).
    #[arg(long, env = "DIRIGENT_TRUST_PROXY")]
    trust_proxy: bool,
    /// Working directory for sessions that do not name one.
    #[arg(long, env = "DIRIGENT_DEFAULT_CWD")]
    default_cwd: Option<PathBuf>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();
    std::fs::create_dir_all(&args.data_dir)
        .with_context(|| format!("cannot create data directory {}", args.data_dir.display()))?;

    let mut config = ServerConfig::new(args.data_dir.clone());
    config.listen = args.listen;
    config.access_token = args.token;
    config.secure_cookies = args.secure_cookies;
    config.trust_proxy = args.trust_proxy;
    if let Some(cwd) = args.default_cwd {
        config.default_cwd = cwd;
    }

    let store = Store::open(&config.database_path()).context("cannot open the database")?;
    if let Some(token) = ensure_access_token(&store, &config).context("cannot set up the access token")? {
        tracing::warn!(
            url = %format!("http://{}/?token={token}", config.listen),
            "no access token configured: generated one; it is shown only now, pair with it once"
        );
    }
    // Recovery of stranded sessions runs in `AppState::new`, so a rebuilt app recovers them too.

    // No agent drivers are configured yet (T7 adds the agents file); the server runs with an empty agent list.
    let listen = config.listen;
    let state = AppState::new(config, store, Vec::new());
    let app = build_app(state);
    let listener =
        tokio::net::TcpListener::bind(listen).await.with_context(|| format!("cannot listen on {listen}"))?;
    tracing::info!(address = %listen, "dirigent listening");
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .await
        .context("server stopped")
}
