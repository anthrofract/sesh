use crate::{project::Project, session};
use anyhow::Result;
use clap::{Parser, Subcommand};
use serde::Serialize;
use std::path::PathBuf;

/// Manage jj workspaces, tmux sessions, and coding agents
#[derive(Debug, Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// List workspaces
    Ls,
    /// Create a workspace, print it, and open its session
    New {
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
    /// Close a workspace's session and keep the workspace
    Close {
        /// Project of the workspace
        project: String,
        /// Workspace to close
        workspace: String,
    },
    /// Remove a workspace and close its session
    Rm {
        /// Project of the workspace
        project: String,
        /// Workspace to remove
        workspace: String,
    },
    /// Clone a git repo as a new project
    Clone {
        /// URL of the git repo
        url: String,
        /// Root to clone into, as a path or a root's directory name; defaults to
        /// the first configured root
        #[arg(long)]
        root: Option<String>,
        /// Project name; defaults to the repo name from the URL
        #[arg(long)]
        name: Option<String>,
    },
}

#[derive(Debug, Serialize)]
pub struct WorkspaceOutput {
    /// `<project>/<workspace>`, unique across all projects.
    id: String,
    root: PathBuf,
    project: String,
    workspace: String,
    path: PathBuf,
    /// Whether the workspace's tmux session is running.
    running: bool,
}

impl WorkspaceOutput {
    pub fn new(project: &Project, workspace: &str) -> Result<Self> {
        Ok(Self {
            id: format!("{}/{workspace}", project.name()),
            root: project.root().to_owned(),
            project: project.name().to_owned(),
            workspace: workspace.to_owned(),
            path: project.workspace_path(workspace)?,
            running: session::is_running(project, workspace)?,
        })
    }
}

pub fn print_json(value: &impl Serialize) -> Result<()> {
    println!("{}", serde_json::to_string_pretty(value)?);
    Ok(())
}
