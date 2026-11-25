use anyhow::Result;
use clap::{Parser, Subcommand};
use harpe_server::{client, daemon, protocol};

#[derive(Parser, Debug)]
#[command(name = "harped", about = "Harpe persistent PTY daemon and client")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand, Debug)]
enum Command {
    /// Run the daemon on the local control pipe.
    Serve {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
    },
    /// List the sessions held by the daemon.
    List {
        #[arg(long, default_value = protocol::DEFAULT_PIPE)]
        pipe: String,
    },
    /// Start a session: harped new -- cmd.exe /c echo HELLO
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
    /// Attach the interactive viewer (Ctrl+Shift+Q detaches).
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
    let cli = Cli::parse();
    match cli.command {
        Command::Serve { pipe } => daemon::run(&pipe).await,
        Command::List { pipe } => client::list(&pipe).await,
        Command::New {
            pipe,
            cols,
            rows,
            command,
        } => client::new(&pipe, &command, cols, rows).await,
        Command::Attach {
            pipe,
            id,
            cols,
            rows,
            fps,
        } => client::attach_view(&pipe, &id, cols, rows, fps).await,
        Command::Stats { pipe, id } => client::stats(&pipe, &id).await,
        Command::Shutdown { pipe } => client::shutdown(&pipe).await,
    }
}
