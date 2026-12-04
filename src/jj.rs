use crate::command::run_captured;
use anyhow::Result;
use std::{fs, path::Path, process::Command, time::SystemTime};

pub fn is_workspace(dir: &Path) -> bool {
    dir.join(".jj").is_dir()
}

/// When jj last recorded an operation, from when it last replaced the op heads of the repo in
/// `default_workspace`.
pub fn last_operation(default_workspace: &Path) -> Option<SystemTime> {
    fs::metadata(default_workspace.join(".jj/repo/op_heads/heads"))
        .and_then(|metadata| metadata.modified())
        .ok()
}

/// `repo` is any workspace of the repo.
pub fn add_workspace(repo: &Path, name: &str, dir: &Path) -> Result<()> {
    // `workspace add` fails if the working copy of `repo` is stale.
    run_captured(jj(repo).args(["workspace", "update-stale"]))?;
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

pub fn forget_workspace(repo: &Path, name: &str) -> Result<()> {
    run_captured(jj(repo).args(["--ignore-working-copy", "workspace", "forget", name]))?;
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

fn jj(repo: &Path) -> Command {
    let mut command = Command::new("jj");
    command.arg("-R").arg(repo);
    command
}
