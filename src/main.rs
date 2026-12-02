mod actions;
mod command;
mod config;
mod jj;
mod project;
mod session;

use anyhow::Result;
use clap::{Parser, Subcommand};
use config::Config;
use project::Projects;
use serde::Serialize;

/// Manage jj workspaces, tmux sessions, and coding agents
#[derive(Debug, Parser)]
#[command(version)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// List workspaces
    Ls,
    /// Create a workspace, print it, and open its session
    Create {
        /// Project to create the workspace in
        project: String,
        /// Name of the new workspace; randomly generated when omitted
        workspace: Option<String>,
    },
    /// Open a workspace's session, creating it if it isn't running
    Open {
        /// Project of the workspace
        project: String,
        /// Workspace to open
        workspace: String,
    },
    /// Remove a workspace and close its session
    Remove {
        /// Project of the workspace
        project: String,
        /// Workspace to remove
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
    session::ensure_inside_tmux()?;
    let config = Config::load()?;
    let mut projects = Projects::discover(&config.roots)?;
    match cli.command {
        Command::Ls => print_json(&actions::list(&projects)?)?,
        Command::Create { project, workspace } => print_json(&actions::create(
            &mut projects,
            &project,
            workspace.as_deref(),
        )?)?,
        Command::Open { project, workspace } => actions::open(&projects, &project, &workspace)?,
        Command::Remove { project, workspace } => {
            actions::remove(&mut projects, &project, &workspace)?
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
