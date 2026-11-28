mod cli;
mod config;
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
    match cli.command {
        Command::Ls => {
            for project in Projects::discover(&config.roots)?.iter() {
                for workspace in project.workspaces() {
                    println!("{}/{workspace}", project.name());
                }
            }
        }
        Command::New { .. } => todo!(),
        Command::Open { .. } => todo!(),
        Command::Close { .. } => todo!(),
        Command::Rm { .. } => todo!(),
        Command::Clone { .. } => todo!(),
    }
    Ok(())
}
