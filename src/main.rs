mod cli;

use clap::Parser;
use cli::{Cli, Command};

fn main() {
    match Cli::parse().command {
        Command::Ls => todo!(),
        Command::New { .. } => todo!(),
        Command::Open { .. } => todo!(),
        Command::Close { .. } => todo!(),
        Command::Rm { .. } => todo!(),
        Command::Clone { .. } => todo!(),
    }
}
