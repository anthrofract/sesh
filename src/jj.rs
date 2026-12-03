use crate::command::run_captured;
use anyhow::Result;
use std::{path::Path, process::Command};

pub fn is_workspace(dir: &Path) -> bool {
    dir.join(".jj").is_dir()
}

/// `repo` is any workspace of the repo.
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

/// Also removes its git worktree.
pub fn forget_workspace(repo: &Path, name: &str) -> Result<()> {
    run_captured(jj(repo).args(["workspace", "forget", name]))?;
    Ok(())
}

pub fn clone(url: &str, dir: &Path) -> Result<()> {
    // `--` keeps a URL starting with `-` from being read as a flag.
    run_captured(
        Command::new("jj")
            .args(["git", "clone", "--colocate", "--", url])
            .arg(dir),
    )?;
    Ok(())
}

/// Colored. Without snapshotting, `@` is as of the last jj command run in `workspace`.
pub fn log(workspace: &Path, limit: usize) -> Result<String> {
    run_captured(jj(workspace).args([
        "log",
        "--color=always",
        "--no-pager",
        "--ignore-working-copy",
        "--limit",
        &limit.to_string(),
    ]))
}

fn jj(repo: &Path) -> Command {
    let mut command = Command::new("jj");
    command.arg("-R").arg(repo);
    command
}
