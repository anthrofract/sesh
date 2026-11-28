use clap::{Parser, Subcommand};

/// Manage jj workspaces, tmux sessions, and coding agents
#[derive(Debug, Parser)]
#[command(version)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// List workspaces and whether their sessions are running
    Ls,
    /// Create a workspace and open its session
    New {
        /// Project to create the workspace in
        project: String,
        /// Name of the new workspace; randomly generated when omitted
        workspace: Option<String>,
        /// Create the session without switching to it
        #[arg(short, long)]
        detach: bool,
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
