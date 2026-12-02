mod cli;
mod command;
mod config;
mod jj;
mod project;
mod session;

use anyhow::Result;
use clap::Parser;
use cli::{Cli, Command};
use config::Config;
use project::Projects;

fn main() -> Result<()> {
    let cli = Cli::parse();
    let config = Config::load()?;
    let mut projects = Projects::discover(&config.roots)?;
    match cli.command {
        Command::Ls => {
            for project in projects.iter() {
                for workspace in project.workspaces() {
                    println!("{}/{workspace}", project.name());
                }
            }
        }
        Command::New { project, workspace } => {
            let project = projects.get_mut(&project)?;
            let workspace = workspace.unwrap_or_else(|| project.unused_workspace_name());
            project.add_workspace(&workspace)?;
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
