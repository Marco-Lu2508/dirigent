//! `dirigent-fake-prime [scenario.json]`: runs a fake daemon until Ctrl-C and
//! prints its socket path on stdout.

use std::io::Write;

use dirigent_fake_prime::{FakePrime, Scenario};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let scenario = match std::env::args().nth(1) {
        Some(path) => Scenario::from_file(path)?,
        None => Scenario::default(),
    };
    let handle = FakePrime::start(scenario);
    let mut out = std::io::stdout();
    writeln!(out, "{}", handle.socket.display())?;
    out.flush()?;
    tokio::signal::ctrl_c().await?;
    handle.stop();
    Ok(())
}
