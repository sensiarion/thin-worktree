use std::path::PathBuf;

use anyhow::Result;
use clap::{Parser, Subcommand};
use rmcp::transport::stdio;
use rmcp::ServiceExt;
use tracing_subscriber::EnvFilter;

use thin_worktree::{hook, server::ThinWorktree, worktree};

#[derive(Parser)]
#[command(name = "thin-worktree", version, about)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the MCP server over stdio (default when no subcommand).
    Serve,
    /// Claude Code hook entry points (used by the bundled plugin).
    #[command(subcommand)]
    Hook(HookCmd),
    /// Create a worktree and COW-clone non-git files into it.
    Create {
        #[arg(long)]
        branch: String,
        #[arg(long)]
        base: Option<String>,
        #[arg(long)]
        path: Option<PathBuf>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// COW-clone non-git files into an EXISTING worktree (idempotent).
    Populate {
        #[arg(long)]
        worktree: PathBuf,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// List worktrees.
    List {
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Show non-git delta between a worktree and the main tree.
    Status {
        #[arg(long)]
        worktree: PathBuf,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// COW-copy non-git paths from a worktree back into the main tree.
    Promote {
        #[arg(long)]
        worktree: PathBuf,
        #[arg(long = "path", required = true)]
        paths: Vec<String>,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
    /// Remove a worktree.
    Remove {
        #[arg(long)]
        worktree: PathBuf,
        #[arg(long)]
        force: bool,
        #[arg(long)]
        repo: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum HookCmd {
    /// Print SessionStart awareness context (stdout becomes session context).
    SessionStart,
    /// PostToolUse(Bash) guarded auto-COW; reads the hook JSON from stdin.
    AutoCow,
}

fn cwd() -> PathBuf {
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

fn print_json<T: serde::Serialize>(value: &T) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}

async fn serve() -> Result<()> {
    let service = ThinWorktree::new()
        .serve(stdio())
        .await
        .inspect_err(|e| tracing::error!("serving error: {e:?}"))?;
    service.waiting().await?;
    Ok(())
}

fn run_cli(command: Command) -> Result<()> {
    match command {
        Command::Serve => unreachable!("handled in main"),
        Command::Create {
            branch,
            base,
            path,
            repo,
        } => {
            let repo = repo.unwrap_or_else(cwd);
            let report = worktree::create(&repo, &branch, base.as_deref(), path.as_deref())?;
            print_json(&report)
        }
        Command::Populate { worktree: wt, repo } => {
            print_json(&worktree::populate(&repo.unwrap_or_else(cwd), &wt)?)
        }
        Command::List { repo } => print_json(&worktree::list(&repo.unwrap_or_else(cwd))?),
        Command::Status { worktree: wt, repo } => {
            print_json(&worktree::status(&repo.unwrap_or_else(cwd), &wt)?)
        }
        Command::Promote {
            worktree: wt,
            paths,
            repo,
        } => print_json(&worktree::promote(&repo.unwrap_or_else(cwd), &wt, &paths)?),
        Command::Remove {
            worktree: wt,
            force,
            repo,
        } => {
            worktree::remove(&repo.unwrap_or_else(cwd), &wt, force)?;
            print_json(&serde_json::json!({ "removed": true }))
        }
        Command::Hook(HookCmd::SessionStart) => {
            println!("{}", hook::session_start());
            Ok(())
        }
        Command::Hook(HookCmd::AutoCow) => {
            if let Some(msg) = hook::auto_cow(std::io::stdin().lock()) {
                println!("{msg}");
            }
            Ok(())
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .with_writer(std::io::stderr)
        .with_ansi(false)
        .init();

    let cli = Cli::parse();
    match cli.command {
        None | Some(Command::Serve) => serve().await,
        Some(command) => tokio::task::spawn_blocking(move || run_cli(command)).await?,
    }
}
