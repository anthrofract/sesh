mod command;
mod config;
mod error;
mod jj;
mod multiplexer;
mod project;
mod sesh;
mod tui;

use anyhow::{Result, bail};
use clap::{Parser, Subcommand};
use config::Config;
use multiplexer::Multiplexer;
use project::DEFAULT_WORKSPACE;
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
        /// Key presses to replay at startup, such as `o` to find and open a workspace
        #[arg(long)]
        keys: Option<String>,
    },
    #[command(flatten)]
    Cli(CliCommand),
}

#[derive(Debug, Subcommand)]
enum CliCommand {
    /// List workspaces
    Ls,
    /// Create a new workspace
    New {
        /// Project for the new workspace
        project: String,
        /// Name of the new workspace, randomly generated when omitted
        workspace: Option<String>,
    },
    /// Open a workspace's session, creating it if it isn't running
    Open {
        /// Project of the workspace
        project: String,
        /// Workspace to open; the default workspace when omitted
        workspace: Option<String>,
    },
    /// Start a workspace's session
    Start {
        /// Project of the workspace
        project: String,
        /// Workspace to start; the default workspace when omitted
        workspace: Option<String>,
        /// Prompt for the agent pane
        #[arg(long)]
        prompt: Option<String>,
    },
    /// Delete a workspace and close its session
    Delete {
        /// Project of the workspace
        project: String,
        /// Workspace to delete
        workspace: String,
    },
    /// Clone a git repo as a new project
    Clone {
        /// URL of the git repo
        url: String,
        /// Configured repo root to clone into, by directory name, such as `work` for `~/work`
        #[arg(long)]
        repo_root: String,
        /// Project name; defaults to the repo name from the URL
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
                bail!("sesh tui must be run inside Tern, rex, or tmux");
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
        CliCommand::Ls => print_json(&sesh.list()?)?,
        CliCommand::New { project, workspace } => {
            print_json(&sesh.new_workspace(&runner, &project, workspace.as_deref(), None)?)?;
        }
        CliCommand::Open { project, workspace } => {
            sesh.open(
                &runner,
                &project,
                workspace.as_deref().unwrap_or(DEFAULT_WORKSPACE),
            )?;
        }
        CliCommand::Start {
            project,
            workspace,
            prompt,
        } => print_json(&sesh.start(
            &runner,
            &project,
            workspace.as_deref().unwrap_or(DEFAULT_WORKSPACE),
            prompt.as_deref(),
        )?)?,
        CliCommand::Delete { project, workspace } => {
            sesh.delete_workspace(&runner, &project, &workspace)?;
        }
        CliCommand::Clone {
            url,
            repo_root,
            name,
        } => {
            print_json(&sesh.clone(&runner, &repo_root, &url, name.as_deref())?)?;
        }
    }
    Ok(())
}

fn print_json(value: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
