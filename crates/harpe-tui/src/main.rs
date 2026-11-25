//! Minimal CLI for the viewer, offline replay and the local control daemon.

use std::path::PathBuf;

use anyhow::{Context, Result};
use clap::{Parser, Subcommand};
use harpe_server::{client, daemon, protocol};

use harpe_tui::run::{run, run_replay, ViewOptions};

#[derive(Parser, Debug)]
#[command(name = "harpe", about = "Harpe terminal viewer and control CLI")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Launch a command and attach the viewer: harpe view -- cmd.exe /c echo HI
    View {
        #[arg(last = true, required = true)]
        command: Vec<String>,
        #[arg(long)]
        record: Option<PathBuf>,
        #[arg(long)]
        stats: Option<PathBuf>,
        #[arg(long, default_value_t = 60)]
        fps: u16,
        #[arg(long, default_value_t = 10_000)]
        scrollback: usize,
    },
    /// Replay a recording without a real terminal.
    Replay {
        input: PathBuf,
        #[arg(long)]
        out: Option<PathBuf>,
        #[arg(long)]
        stats: Option<PathBuf>,
    },
    /// Control the persistent session daemon.
    Server {
        #[command(subcommand)]
        command: ServerCommand,
    },
}

#[derive(Subcommand, Debug)]
enum ServerCommand {
    /// Run the daemon on the local control pipe.
    Serve {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
    },
    /// List sessions held by the daemon.
    List {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
    },
    /// Start a session: harpe server new -- cmd.exe /c echo HELLO
    New {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        #[arg(long, default_value_t = 80)]
        cols: u16,
        #[arg(long, default_value_t = 24)]
        rows: u16,
        #[arg(last = true, required = true)]
        command: Vec<String>,
    },
    /// Attach the daemon-side viewer (Ctrl+Shift+Q detaches).
    Attach {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        id: String,
        #[arg(long, default_value_t = 120)]
        cols: u16,
        #[arg(long, default_value_t = 40)]
        rows: u16,
        #[arg(long, default_value_t = 60)]
        fps: u16,
    },
    /// Show scrollback and process statistics for a session.
    Stats {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        id: String,
    },
    /// Ask the daemon to shut down gracefully.
    Shutdown {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::View {
            command,
            record,
            stats,
            fps,
            scrollback,
        } => {
            let stats_value = run(ViewOptions {
                command,
                cols: 80,
                rows: 24,
                fps,
                scrollback_lines: scrollback,
                record,
                max_ms: None,
            })?;
            if let Some(path) = stats {
                write_json(&path, &stats_value)?;
            } else {
                eprintln!("{}", serde_json::to_string(&stats_value)?);
            }
            Ok(())
        }
        Command::Replay { input, out, stats } => {
            let report = run_replay(
                &input,
                out.as_deref(),
                stats.as_deref(),
                1,
            )?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Command::Server { command } => match command {
            ServerCommand::Serve { pipe } => daemon::run(&pipe).await,
            ServerCommand::List { pipe } => client::list(&pipe).await,
            ServerCommand::New {
                pipe,
                cols,
                rows,
                command,
            } => client::new(&pipe, &command, cols, rows).await,
            ServerCommand::Attach {
                pipe,
                id,
                cols,
                rows,
                fps,
            } => client::attach_view(&pipe, &id, cols, rows, fps).await,
            ServerCommand::Stats { pipe, id } => client::stats(&pipe, &id).await,
            ServerCommand::Shutdown { pipe } => client::shutdown(&pipe).await,
        },
    }
}

fn write_json<T: serde::Serialize>(path: &std::path::Path, value: &T) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let text = serde_json::to_string_pretty(value)?;
    std::fs::write(path, text).with_context(|| format!("write {}", path.display()))
}
