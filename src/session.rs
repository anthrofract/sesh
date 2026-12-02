//! The tmux session of each workspace.

use crate::{
    command::run_captured,
    project::{Project, Projects},
};
use anyhow::{Context, Result, bail};
use std::{collections::HashSet, env, os::unix::process::CommandExt, path::Path, process::Command};

pub fn open(project: &Project, workspace: &str) -> Result<bool> {
    let name = name(project, workspace);
    let started = !exists(&name)?;
    if started {
        create(&name, &project.workspace_path(workspace)?)?;
    }
    if inside_tmux() {
        tmux(&["switch-client", "-t", &target(&name)])?;
    } else {
        attach(&name)?;
    }
    Ok(started)
}

pub fn close(project: &Project, workspace: &str) -> Result<bool> {
    let name = name(project, workspace);
    let running = exists(&name)?;
    if running {
        tmux(&["kill-session", "-t", &target(&name)])?;
    }
    Ok(running)
}

/// Closes the session sesh runs in last, so the others still close.
pub fn close_all(project: &Project) -> Result<usize> {
    let output = tmux(&["display-message", "-p", "#S"])?;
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
    let output = tmux(&["list-sessions", "-F", "#{session_name}"])?;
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
    let output = tmux(&["display-message", "-p", "#S"])?;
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
    if !inside_tmux() {
        bail!("sesh must be run inside tmux");
    }
    Ok(())
}

fn inside_tmux() -> bool {
    env::var_os("TMUX").is_some()
}

fn tmux(args: &[&str]) -> Result<String> {
    run_captured(Command::new("tmux").args(args))
}

/// Only returns if tmux fails, so detaching drops you back in the shell.
fn attach(name: &str) -> Result<()> {
    let err = Command::new("tmux")
        .args(["attach-session", "-t", &target(name)])
        .exec();
    Err(err).context("failed to run tmux")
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
    let dir = dir.to_str().context("workspace path is not valid UTF-8")?;
    tmux(&["new-session", "-d", "-s", name, "-c", dir])?;
    Ok(())
}
