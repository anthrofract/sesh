use crate::command::run_captured;
use anyhow::Result;
use std::{path::Path, process::Command};

/// Whether `dir` is a jj workspace.
pub fn is_workspace(dir: &Path) -> bool {
    dir.join(".jj").is_dir()
}

/// Creates a workspace named `name` in `dir`, starting at trunk, for the repo that `repo` is a
/// workspace of. The workspace is colocated with git, as a git worktree.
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

/// Forgets the workspace named `name`, along with its git worktree. Its files are left in place.
pub fn forget_workspace(repo: &Path, name: &str) -> Result<()> {
    run_captured(jj(repo).args(["workspace", "forget", name]))?;
    Ok(())
}

/// A jj command operating on the repo that `repo` is a workspace of.
fn jj(repo: &Path) -> Command {
    let mut command = Command::new("jj");
    command.arg("-R").arg(repo);
    command
}
