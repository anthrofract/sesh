use crate::command::run_captured;
use anyhow::Result;
use std::{path::Path, process::Command};

pub fn is_workspace(dir: &Path) -> bool {
    dir.join(".jj").is_dir()
}

/// Creates a colocated workspace at trunk. `repo` is any existing workspace of the repo.
pub fn add_workspace(repo: &Path, name: &str, dir: &Path) -> Result<()> {
    run_captured(
        jj(repo)
            .args([
                "workspace",
                "add",
                "--name",
                name,
                "--colocate",
                "-r",
                "trunk()",
            ])
            .arg(dir),
    )?;
    Ok(())
}

/// Also removes its git worktree, but leaves its files in place.
pub fn forget_workspace(repo: &Path, name: &str) -> Result<()> {
    run_captured(jj(repo).args(["workspace", "forget", name]))?;
    Ok(())
}

fn jj(repo: &Path) -> Command {
    let mut command = Command::new("jj");
    command.arg("-R").arg(repo);
    command
}
