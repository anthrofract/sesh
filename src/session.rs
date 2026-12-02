//! The tmux session of each workspace.

use crate::{
    command::run_captured,
    project::{Project, Projects},
};
use anyhow::{Context, Result, bail};
use std::{collections::HashSet, env, path::Path, process::Command};

pub fn open(project: &Project, workspace: &str) -> Result<bool> {
    let name = name(project, workspace);
    let started = !exists(&name)?;
    if started {
        create(&name, &project.workspace_path(workspace)?)?;
    }
    run_captured(Command::new("tmux").args(["switch-client", "-t", &target(&name)]))?;
    Ok(started)
}

pub fn close(project: &Project, workspace: &str) -> Result<bool> {
    let name = name(project, workspace);
    let running = exists(&name)?;
    if running {
        run_captured(Command::new("tmux").args(["kill-session", "-t", &target(&name)]))?;
    }
    Ok(running)
}

/// Closes the session sesh runs in last, so the others still close. Returns how many were running.
pub fn close_all(project: &Project) -> Result<usize> {
    let output = run_captured(Command::new("tmux").args(["display-message", "-p", "#S"]))?;
    let (current, others): (Vec<_>, Vec<_>) = project
        .workspaces()
        .iter()
        .partition(|workspace| name(project, workspace) == output.trim());
    let closed = others
        .into_iter()
        .chain(current)
        .map(|workspace| close(project, workspace))
        .collect::<Result<Vec<_>>>()?;
    Ok(closed.into_iter().filter(|closed| *closed).count())
}

/// Ids of the workspaces whose session is running.
pub fn running(projects: &Projects) -> Result<HashSet<String>> {
    let output =
        run_captured(Command::new("tmux").args(["list-sessions", "-F", "#{session_name}"]))?;
    let sessions: HashSet<&str> = output.lines().collect();
    Ok(projects
        .list()
        .iter()
        .flat_map(|project| {
            project
                .workspaces()
                .iter()
                .filter(|workspace| sessions.contains(name(project, workspace).as_str()))
                .map(|workspace| project.workspace_id(workspace))
        })
        .collect())
}

/// The id of the workspace whose session sesh runs in, or tmux's name for the session if it
/// belongs to no workspace.
pub fn current(projects: &Projects) -> Result<String> {
    let output = run_captured(Command::new("tmux").args(["display-message", "-p", "#S"]))?;
    let session = output.trim();
    let workspace = projects.list().iter().find_map(|project| {
        project
            .workspaces()
            .iter()
            .find(|workspace| name(project, workspace) == session)
            .map(|workspace| project.workspace_id(workspace))
    });
    Ok(workspace.unwrap_or_else(|| session.to_owned()))
}

pub fn ensure_inside_tmux() -> Result<()> {
    if env::var_os("TMUX").is_none() {
        bail!("sesh must be run inside tmux");
    }
    Ok(())
}

/// `<project>/<workspace>`, with `_` replacing `.`, `:` and `$`, which tmux can't target.
fn name(project: &Project, workspace: &str) -> String {
    project
        .workspace_id(workspace)
        .replace(['.', ':', '$'], "_")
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
