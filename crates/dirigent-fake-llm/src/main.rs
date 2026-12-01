//! Binary entry point: `dirigent-fake-llm --script <file.json> [--addr 127.0.0.1:0] [--port-file <path>]`.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use dirigent_fake_llm::{Script, serve_on};

#[tokio::main]
async fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let mut script_path: Option<PathBuf> = None;
    let mut addr: SocketAddr = "127.0.0.1:0".parse()?;
    let mut port_file: Option<PathBuf> = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--script" => script_path = args.next().map(PathBuf::from),
            "--addr" => addr = args.next().context("--addr needs a value")?.parse()?,
            "--port-file" => port_file = args.next().map(PathBuf::from),
            other => bail!("unknown argument: {other}"),
        }
    }
    let script_path = script_path.context("--script <file> is required")?;
    let text = std::fs::read_to_string(&script_path)
        .with_context(|| format!("reading {}", script_path.display()))?;
    let script = Script::from_json(&text)?;

    let listener = tokio::net::TcpListener::bind(addr).await?;
    let bound = listener.local_addr()?;
    if let Some(path) = port_file {
        std::fs::write(&path, bound.port().to_string())
            .with_context(|| format!("writing {}", path.display()))?;
    }
    eprintln!("dirigent-fake-llm listening on {bound}");
    serve_on(listener, script).await?;
    Ok(())
}
