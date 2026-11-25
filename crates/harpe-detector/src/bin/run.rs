//! Recording runner CLI.
//!   cargo run -p harpe-detector -- run <recording.jsonl>

use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use harpe_detector::runner::{self, RunOptions};

#[derive(Parser)]
#[command(name = "harpe-detector")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Replay a recording and print transitions and accuracy.
    Run {
        recording: PathBuf,
        /// JSON rule file (defaults to the embedded rules).
        #[arg(long)]
        config: Option<PathBuf>,
        /// Ignore events from other sessions.
        #[arg(long)]
        session: Option<String>,
        /// Matching window against ground truth, in milliseconds (default 5000).
        #[arg(long, default_value_t = 5000)]
        tolerance_ms: u64,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    match cli.command {
        Command::Run {
            recording,
            config,
            session,
            tolerance_ms,
        } => {
            let options = RunOptions {
                config,
                session_filter: session,
                tolerance_ms,
            };
            let report = runner::run(&recording, &options)?;
            runner::print_report(&report);
        }
    }
    Ok(())
}
