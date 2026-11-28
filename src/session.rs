//! A session is the tmux session of a workspace. The workspace exists on disk whether or not its
//! session is running.

use crate::project::Project;
use anyhow::{Context, Result, bail};
use std::{env, os::unix::process::CommandExt, path::Path, process::Command};

/// Switches to the workspace's session, or attaches to it when outside tmux, starting it in the
/// workspace's directory first if it isn't running.
pub fn open(project: &Project, workspace: &str) -> Result<()> {
    let name = name(project, workspace);
    if !exists(&name)? {
        create(&name, &project.workspace_path(workspace)?)?;
    }
    if inside_tmux() {
        run_captured(Command::new("tmux").args(["switch-client", "-t", &target(&name)]))?;
        Ok(())
    } else {
        let err = Command::new("tmux")
            .args(["attach-session", "-t", &target(&name)])
            .exec();
        Err(err).context("failed to run tmux attach-session")
    }
}

/// Kills the workspace's session if it's running.
pub fn close(project: &Project, workspace: &str) -> Result<()> {
    let name = name(project, workspace);
    if exists(&name)? {
        run_captured(Command::new("tmux").args(["kill-session", "-t", &target(&name)]))?;
    }
    Ok(())
}

/// Whether the workspace's session is running.
pub fn is_running(project: &Project, workspace: &str) -> Result<bool> {
    exists(&name(project, workspace))
}

/// The name of a workspace's session, `<project>/<workspace>`, which identifies it in tmux. tmux
/// can't target a session whose name contains `.` or `:`, which it parses as window and pane
/// separators, or starts with `$`, which marks a session ID, so these are replaced with `_`.
fn name(project: &Project, workspace: &str) -> String {
    format!("{}/{workspace}", project.name()).replace(['.', ':', '$'], "_")
}

/// A target matching exactly the session named `name`, rather than any session whose name starts
/// with it.
fn target(name: &str) -> String {
    format!("={name}")
}

/// Whether a session named `name` exists. No running server means no sessions.
fn exists(name: &str) -> Result<bool> {
    let output = Command::new("tmux")
        .args(["has-session", "-t", &target(name)])
        .output()
        .context("failed to run tmux")?;
    Ok(output.status.success())
}

/// Creates a detached session named `name`, starting in `dir`.
fn create(name: &str, dir: &Path) -> Result<()> {
    run_captured(
        Command::new("tmux")
            .args(["new-session", "-d", "-s", name, "-c"])
            .arg(dir),
    )?;
    Ok(())
}

/// Whether this process is running inside a tmux session.
fn inside_tmux() -> bool {
    env::var_os("TMUX").is_some()
}

/// Runs a non-interactive tmux command with its output captured, and returns its stdout, or an
/// error containing its stderr when it fails.
fn run_captured(command: &mut Command) -> Result<String> {
    let output = command.output().context("failed to run tmux")?;
    if !output.status.success() {
        bail!("tmux: {}", String::from_utf8_lossy(&output.stderr).trim());
    }
    String::from_utf8(output.stdout).context("tmux printed invalid UTF-8")
}
