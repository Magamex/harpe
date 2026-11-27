//! Minimal CLI for the viewer, offline replay and the local control daemon.

use std::path::PathBuf;

use anyhow::{bail, Context, Result};
use clap::{Parser, Subcommand};
use harpe_memory::{AddRequest, MemoryStore};
use harpe_server::{client, daemon, protocol};

use harpe_tui::layout::LayoutMode;
use harpe_tui::mux::Prefix;
use harpe_tui::mux_run::{resolve_tabs, run_mux};
use harpe_tui::run::{run, run_agents, run_replay, ViewOptions};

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
    /// Live agent sidebar with states, notices and bounded resources.
    Agents {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        #[arg(long, default_value_t = 250)]
        interval_ms: u64,
    },
    /// Full-screen multiplexor: one pane per session, prefix-key control.
    Mux {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
        #[arg(long, default_value_t = 60)]
        fps: u16,
        #[arg(long, default_value = "ctrl-b")]
        prefix: String,
        #[arg(long, default_value = "even-horizontal")]
        layout: String,
        /// Tab group: [workspace/][name:]id1,id2. Repeat for more tabs.
        #[arg(long = "tab")]
        tabs: Vec<String>,
        /// Tmux-pure mode: no agent states or notices, just panes and resources.
        #[arg(long)]
        plain: bool,
        /// Session ids; when omitted, every live session is attached.
        #[arg(trailing_var_arg = true)]
        ids: Vec<String>,
    },
    /// Project memory stored as plain Markdown files in the repo.
    Memory {
        /// Directory holding the entries; no global config is written.
        #[arg(long, default_value = ".harpe/memory")]
        dir: PathBuf,
        #[command(subcommand)]
        command: MemoryCommand,
    },
    /// Control the persistent session daemon.
    Server {
        #[command(subcommand)]
        command: ServerCommand,
    },
}

#[derive(Subcommand, Debug)]
enum MemoryCommand {
    /// Create the memory directory and an empty `.gitkeep`.
    Init,
    /// Add a decision, convention or learning as one Markdown file.
    Add {
        #[arg(long)]
        title: String,
        #[arg(long, default_value = "note")]
        kind: String,
        /// Why the entry exists; required by the file format.
        #[arg(long)]
        why: String,
        #[arg(long = "tag")]
        tags: Vec<String>,
        #[arg(long)]
        body: Option<String>,
        /// Read the Markdown body from a file instead of `--body`.
        #[arg(long = "body-file")]
        body_file: Option<PathBuf>,
    },
    /// Search entries by substring; output is JSON.
    Search {
        query: String,
        #[arg(long)]
        tag: Option<String>,
        #[arg(long, default_value_t = 10)]
        limit: usize,
    },
    /// Print one entry as stored Markdown.
    Show { id: String },
    /// Print a bounded digest suitable for an agent's context.
    Context {
        #[arg(long, default_value_t = 10)]
        limit: usize,
        #[arg(long, default_value_t = 2_000)]
        max_chars: usize,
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
        #[arg(long)]
        cols: Option<u16>,
        #[arg(long)]
        rows: Option<u16>,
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

#[tokio::main(flavor = "multi_thread", worker_threads = 4)]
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
            let report = run_replay(&input, out.as_deref(), stats.as_deref(), 1)?;
            println!("{}", serde_json::to_string_pretty(&report)?);
            Ok(())
        }
        Command::Agents { pipe, interval_ms } => {
            run_agents(&pipe, std::time::Duration::from_millis(interval_ms)).await
        }
        Command::Mux {
            pipe,
            fps,
            prefix,
            layout,
            tabs,
            plain,
            ids,
        } => {
            let prefix = Prefix::parse(&prefix)?;
            let layout = LayoutMode::parse(&layout).unwrap_or_default();
            let specs = resolve_tabs(&pipe, tabs, ids).await?;
            run_mux(&pipe, specs, layout, prefix, fps, plain).await
        }
        Command::Memory { dir, command } => {
            let store = MemoryStore::new(dir);
            match command {
                MemoryCommand::Init => {
                    println!("{}", store.init()?.display());
                    Ok(())
                }
                MemoryCommand::Add {
                    title,
                    kind,
                    why,
                    tags,
                    body,
                    body_file,
                } => {
                    if body.is_some() && body_file.is_some() {
                        bail!("use either --body or --body-file, not both");
                    }
                    let body = match body_file {
                        Some(path) => std::fs::read_to_string(&path)
                            .with_context(|| format!("read {}", path.display()))?,
                        None => body.unwrap_or_default(),
                    };
                    let entry = store.add(&AddRequest {
                        title,
                        kind,
                        why,
                        tags,
                        body,
                        now: std::time::SystemTime::now(),
                    })?;
                    println!("{}", serde_json::to_string_pretty(&entry)?);
                    Ok(())
                }
                MemoryCommand::Search { query, tag, limit } => {
                    let hits = store.search(&query, tag.as_deref(), limit)?;
                    println!("{}", serde_json::to_string_pretty(&hits)?);
                    Ok(())
                }
                MemoryCommand::Show { id } => {
                    print!("{}", store.get(&id)?.to_markdown());
                    Ok(())
                }
                MemoryCommand::Context { limit, max_chars } => {
                    print!("{}", store.context(limit, max_chars)?);
                    Ok(())
                }
            }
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
