//! `dirigent`: run the Dirigent server.

use std::net::SocketAddr;

use anyhow::Context;
use clap::Parser;

/// Command-line options.
#[derive(Debug, Parser)]
#[command(name = "dirigent", version, about = "Conduct every AI coding agent from one fast workspace")]
struct Args {
    /// Address to listen on.
    #[arg(long, env = "DIRIGENT_LISTEN", default_value = "127.0.0.1:3080")]
    listen: SocketAddr,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()),
        )
        .init();
    let args = Args::parse();
    let listener = tokio::net::TcpListener::bind(args.listen)
        .await
        .with_context(|| format!("cannot listen on {}", args.listen))?;
    tracing::info!(address = %args.listen, "dirigent listening");
    axum::serve(listener, dirigent_server::router()).await.context("server stopped")
}
