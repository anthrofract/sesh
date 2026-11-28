mod cli;
mod config;
mod project;

use anyhow::Result;
use clap::Parser;
use cli::{Cli, Command};
use config::Config;

fn main() -> Result<()> {
    let cli = Cli::parse();
    let _config = Config::load()?;
    match cli.command {
        Command::Ls => todo!(),
        Command::New { .. } => todo!(),
        Command::Open { .. } => todo!(),
        Command::Close { .. } => todo!(),
        Command::Rm { .. } => todo!(),
        Command::Clone { .. } => todo!(),
    }
}
