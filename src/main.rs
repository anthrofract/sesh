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
        /// Workspace to start
        workspace: String,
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
    if matches!(cli.command, Command::Tui { .. }) {
        session::ensure_inside_tmux()?;
    }
    let config = Config::load()?;
    match cli.command {
        Command::Tui { keys } => tui::run(config, keys.as_deref())?,
        Command::Ls => {
            let projects = Projects::discover(&config.roots)?;
            print_json(&actions::list(&projects)?)?;
        }
        Command::New { project, workspace } => {
            let mut projects = Projects::discover(&config.roots)?;
            let project = projects.get_mut(&project)?;
            print_json(&actions::new_workspace(project, workspace.as_deref())?)?;
        }
        Command::Open { project, workspace } => {
            let projects = Projects::discover(&config.roots)?;
            let workspace = workspace.as_deref().unwrap_or(DEFAULT_WORKSPACE);
            actions::open(projects.get(&project)?, workspace, &config.windows)?;
        }
        Command::Start {
            project,
            workspace,
            prompt,
        } => {
            let projects = Projects::discover(&config.roots)?;
            let project = projects.get(&project)?;
            let info = actions::start(project, &workspace, &config.windows, prompt.as_deref())?;
            print_json(&info)?;
        }
        Command::Delete { project, workspace } => {
            let mut projects = Projects::discover(&config.roots)?;
            actions::delete_workspace(projects.get_mut(&project)?, &workspace)?;
        }
        Command::Clone { url, root, name } => {
            let mut projects = Projects::discover(&config.roots)?;
            print_json(&actions::clone(
                &mut projects,
                &root,
                &url,
                name.as_deref(),
            )?)?;
        }
    }
    Ok(())
}

fn print_json(value: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
