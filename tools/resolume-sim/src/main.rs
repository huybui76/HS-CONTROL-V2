use std::net::SocketAddr;
use std::path::PathBuf;
use std::thread;

use anyhow::Context;
use clap::Parser;
use resolume_sim::{Sim, SimConfig};

/// Fake Resolume: prints every OSC message it receives.
#[derive(Debug, Parser)]
#[command(version, about)]
struct Args {
    /// UDP address to listen on.
    #[arg(long, default_value = "0.0.0.0:7001")]
    bind: SocketAddr,
    /// Append received messages to this JSONL file.
    #[arg(long)]
    jsonl: Option<PathBuf>,
    /// Echo every packet to this host:port (feedback imitation).
    #[arg(long)]
    reply: Option<SocketAddr>,
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    let mut config = SimConfig::new(args.bind);
    config.jsonl = args.jsonl;
    config.reply_to = args.reply;
    let sim = Sim::start(config).with_context(|| format!("cannot bind {}", args.bind))?;
    eprintln!("resolume-sim listening on {}", sim.local_addr());
    loop {
        if let Some(rec) = sim.recv_timeout(std::time::Duration::from_millis(250)) {
            println!("{:>14} ns  {}  {:?}", rec.recv_ns, rec.addr, rec.args);
        } else {
            thread::yield_now();
        }
    }
}
