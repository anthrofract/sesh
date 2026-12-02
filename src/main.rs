mod cli;
mod command;
mod config;
mod jj;
mod project;
mod session;

use anyhow::Result;
use clap::Parser;
use cli::{Cli, Command, WorkspaceOutput};
use config::Config;
use project::Projects;

fn main() -> Result<()> {
    let cli = Cli::parse();
    session::ensure_inside_tmux()?;
    let config = Config::load()?;
    let mut projects = Projects::discover(&config.roots)?;
    match cli.command {
        Command::Ls => {
            let workspaces = projects
                .iter()
                .flat_map(|project| {
                    project
                        .workspaces()
                        .map(|workspace| WorkspaceOutput::new(project, workspace))
                })
                .collect::<Result<Vec<_>>>()?;
            cli::print_json(&workspaces)?;
        }
        Command::New { project, workspace } => {
            let project = projects.get_mut(&project)?;
            let workspace = workspace.unwrap_or_else(|| project.unused_workspace_name());
            project.add_workspace(&workspace)?;
            cli::print_json(&WorkspaceOutput::new(project, &workspace)?)?;
            session::open(project, &workspace)?;
        }
        Command::Open { project, workspace } => {
            session::open(projects.get(&project)?, &workspace)?;
        }
        Command::Close { project, workspace } => {
            session::close(projects.get(&project)?, &workspace)?;
        }
        Command::Rm { project, workspace } => {
            let project = projects.get_mut(&project)?;
            project.remove_workspace(&workspace)?;
            session::close(project, &workspace)?;
        }
        Command::Clone { .. } => todo!(),
    }
    Ok(())
}
