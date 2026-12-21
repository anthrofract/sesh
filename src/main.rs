mod command;
mod config;
mod error;
mod jj;
mod multiplexer;
mod repo;
mod sesh;
mod task;
mod tui;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use config::Config;
use error::UserError;
use multiplexer::Multiplexer;
use serde::Serialize;
use sesh::Sesh;

/// Runs sesh
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Run the TUI
    Tui {
        /// Key presses to replay at startup
        #[arg(long)]
        keys: Option<String>,
    },
    #[command(flatten)]
    Cli(CliCommand),
}

#[derive(Debug, Subcommand)]
enum CliCommand {
    /// List tasks
    Ls,
    /// Show a task or repo default session
    Show {
        /// Task or repo name; defaults to the current managed session, then the enclosing task
        name: Option<String>,
    },
    /// Create a new task
    New {
        /// Repos to check out
        repos: Vec<String>,
        /// Task name, randomly generated when omitted
        #[arg(long)]
        name: Option<String>,
        /// Revision to check out instead of trunk() (single repo only)
        #[arg(short, long)]
        revision: Option<String>,
    },
    /// Check out a repo into a task
    Checkout {
        repo: String,
        /// Target task; defaults to the session's task, or the enclosing task outside managed sessions
        #[arg(long)]
        task: Option<String>,
        /// Revision to check out instead of trunk()
        #[arg(short, long)]
        revision: Option<String>,
    },
    /// Remove a checked-out repo from a task
    Drop {
        repo: String,
        /// Target task; defaults to the session's task, or the enclosing task outside managed sessions
        #[arg(long)]
        task: Option<String>,
    },
    /// Open a task or repo default session, creating it if it isn't running
    Open { name: String },
    /// Start a task or repo default session
    Start {
        name: String,
        /// Prompt for the agent pane
        #[arg(long)]
        prompt: Option<String>,
    },
    /// Delete a task, its checkouts, and its session
    Delete { task: String },
    /// List available repos
    Repos,
    /// Clone a git repo
    Clone {
        /// URL of the git repo
        url: String,
        /// Configured repo root to clone into, by directory name, such as `work` for `~/work`
        #[arg(long)]
        repo_root: String,
        /// Repo name; defaults to the name from the URL
        #[arg(long)]
        name: Option<String>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut config = Config::load()?;
    let refresh_interval = config.refresh_interval;
    let detected = Multiplexer::detect(config.shell.take());
    let inside_multiplexer = detected.is_some();
    let sesh = Sesh::new(detected.unwrap_or_default(), config);
    match cli.command {
        Command::Tui { keys } => {
            if !inside_multiplexer {
                bail!(UserError(
                    "sesh tui must be run inside Tern, rex, or tmux".to_owned()
                ));
            }
            tui::run(sesh, keys.as_deref(), refresh_interval)
        }
        Command::Cli(command) => run_cli(sesh, command),
    }
}

fn run_cli(mut sesh: Sesh, command: CliCommand) -> Result<()> {
    sesh.load()?;
    let runner = command::Runner::default();
    match command {
        CliCommand::Ls => print_json(&sesh.list()?),
        CliCommand::Show { name } => print_json(&sesh.show(name.as_deref())?),
        CliCommand::New {
            repos,
            name,
            revision,
        } => print_json(&sesh.new_task(&runner, name.as_deref(), &repos, revision.as_deref())?),
        CliCommand::Checkout {
            repo,
            task,
            revision,
        } => print_json(&sesh.checkout(&runner, task.as_deref(), &repo, revision.as_deref())?),
        CliCommand::Drop { repo, task } => {
            print_json(&sesh.drop_checkout(&runner, task.as_deref(), &repo)?)
        }
        CliCommand::Open { name } => sesh.open(&runner, &name),
        CliCommand::Start { name, prompt } => {
            print_json(&sesh.start(&runner, &name, prompt.as_deref())?)
        }
        CliCommand::Delete { task } => sesh.delete_task(&runner, &task),
        CliCommand::Repos => print_json(&sesh.list_repos()?),
        CliCommand::Clone {
            url,
            repo_root,
            name,
        } => print_json(&sesh.clone_repo(&runner, &repo_root, &url, name.as_deref())?),
    }
}

fn print_json(value: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
