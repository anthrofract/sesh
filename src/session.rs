//! The tmux session of each workspace.

use crate::{command::run_captured, project::Project};
use anyhow::{Context, Result, bail};
use std::{env, path::Path, process::Command};

/// Starts the session first if it isn't running.
pub fn open(project: &Project, workspace: &str) -> Result<()> {
    let name = name(project, workspace);
    if !exists(&name)? {
        create(&name, &project.workspace_path(workspace)?)?;
    }
    run_captured(Command::new("tmux").args(["switch-client", "-t", &target(&name)]))?;
    Ok(())
}

pub fn close(project: &Project, workspace: &str) -> Result<()> {
    let name = name(project, workspace);
    if exists(&name)? {
        run_captured(Command::new("tmux").args(["kill-session", "-t", &target(&name)]))?;
    }
    Ok(())
}

pub fn is_running(project: &Project, workspace: &str) -> Result<bool> {
    exists(&name(project, workspace))
}

pub fn ensure_inside_tmux() -> Result<()> {
    if env::var_os("TMUX").is_none() {
        bail!("sesh must be run inside tmux");
    }
    Ok(())
}

/// `<project>/<workspace>`, with `_` replacing `.`, `:` and `$`, which break tmux targets.
fn name(project: &Project, workspace: &str) -> String {
    format!("{}/{workspace}", project.name()).replace(['.', ':', '$'], "_")
}

/// `=` matches the name exactly rather than as a prefix.
fn target(name: &str) -> String {
    format!("={name}")
}

/// No running server means no sessions.
fn exists(name: &str) -> Result<bool> {
    let output = Command::new("tmux")
        .args(["has-session", "-t", &target(name)])
        .output()
        .context("failed to run tmux")?;
    Ok(output.status.success())
}

fn create(name: &str, dir: &Path) -> Result<()> {
    run_captured(
        Command::new("tmux")
            .args(["new-session", "-d", "-s", name, "-c"])
            .arg(dir),
    )?;
    Ok(())
}
