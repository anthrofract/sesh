mod actions;
mod command;
mod config;
mod error;
mod jj;
mod project;
mod session;
mod tui;

use anyhow::Result;
use clap::{Parser, Subcommand};
use config::Config;
use project::{DEFAULT_WORKSPACE, Projects};
use serde::Serialize;
use std::path::PathBuf;

/// Runs sesh
#[derive(Debug, Parser)]
#[command(version, args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Quit the TUI after switching to a session, for running it in a tmux popup
    #[arg(long)]
    popup: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List workspaces
    Ls,
    /// Make a new workspace and print it
    New {
        /// Project for the new workspace
        project: String,
        /// Name of the new workspace; randomly generated when omitted
        workspace: Option<String>,
    },
    /// Open a workspace's session, creating it if it isn't running. Outside tmux, attach to it
    Open {
        /// Project of the workspace
        project: String,
        /// Workspace to open; the default workspace when omitted
        workspace: Option<String>,
    },
    /// Delete a workspace and close its session
    Delete {
        /// Project of the workspace
        project: String,
        /// Workspace to delete
        workspace: String,
    },
    /// Clone a git repo as a new project, without starting its session
    Clone {
        /// URL of the git repo
        url: String,
        /// Configured root to clone into, by directory name, such as `work` for `~/work`
        #[arg(long)]
        root: String,
        /// Project name; defaults to the repo name from the URL
        #[arg(long)]
        name: Option<String>,
    },
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    if !matches!(cli.command, Some(Command::Open { .. })) {
        session::ensure_inside_tmux()?;
    }
    let config = Config::load()?;
    match cli.command {
        None => tui::run(config.roots, cli.popup),
        Some(command) => run_command(command, &config.roots),
    }
}

fn run_command(command: Command, roots: &[PathBuf]) -> Result<()> {
    let mut projects = Projects::discover(roots)?;
    match command {
        Command::Ls => print_json(&actions::list(&projects)?)?,
        Command::New { project, workspace } => print_json(&actions::new_workspace(
            projects.get_mut(&project)?,
            workspace.as_deref(),
        )?)?,
        Command::Open { project, workspace } => {
            let workspace = workspace.as_deref().unwrap_or(DEFAULT_WORKSPACE);
            actions::open(projects.get(&project)?, workspace)?;
        }
        Command::Delete { project, workspace } => {
            actions::delete_workspace(projects.get_mut(&project)?, &workspace)?;
        }
        Command::Clone { url, root, name } => print_json(&actions::clone(
            &mut projects,
            &root,
            &url,
            name.as_deref(),
        )?)?,
    }
    Ok(())
}

fn print_json(value: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
