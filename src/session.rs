//! The tmux session of each workspace.

use crate::{
    command::run_captured,
    config::{Pane, Window},
    error::UserError,
    project::{Project, Projects},
};
use anyhow::{Context, Result, bail};
use std::{collections::HashSet, env, os::unix::process::CommandExt, path::Path, process::Command};

const PROMPT_VARIABLE: &str = "SESH_PROMPT";
const AGENT_OPTION: &str = "@sesh-agent";

/// Starts the session from `windows` if it isn't running, then switches to it.
pub fn open(project: &Project, workspace: &str, windows: &[Window]) -> Result<()> {
    let name = name(project, workspace);
    if !exists(&name)? {
        create(&name, &project.workspace_path(workspace)?, windows, None)?;
    }
    if inside_tmux() {
        tmux(&["switch-client", "-t", &target(&name)])?;
    } else {
        attach(&name)?;
    }
    Ok(())
}

/// Starts the session from `windows` in the background, giving the agent `prompt`.
pub fn start(
    project: &Project,
    workspace: &str,
    windows: &[Window],
    prompt: Option<&str>,
) -> Result<()> {
    let name = name(project, workspace);
    if exists(&name)? {
        let id = project.workspace_id(workspace);
        bail!(UserError(format!("Session '{id}' is already running.")));
    }
    create(&name, &project.workspace_path(workspace)?, windows, prompt)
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
    let current = current_name()?;
    let (current, others): (Vec<_>, Vec<_>) = project
        .workspaces()
        .iter()
        .partition(|workspace| name(project, workspace) == current);
    let closed = others
        .into_iter()
        .chain(current)
        .map(|workspace| close(project, workspace))
        .collect::<Result<Vec<_>>>()?;
    Ok(closed.into_iter().filter(|closed| *closed).count())
}

/// Ids of the workspaces whose session is running. Without a tmux server, `list-sessions` fails and
/// prints nothing, so there are no sessions.
pub fn running(projects: &Projects) -> Result<HashSet<String>> {
    let output = Command::new("tmux")
        .args(["list-sessions", "-F", "#{session_name}"])
        .output()
        .context("failed to run tmux")?;
    let output = String::from_utf8_lossy(&output.stdout);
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
    let session = current_name()?;
    let workspace = projects.list().iter().find_map(|project| {
        project
            .workspaces()
            .iter()
            .find(|workspace| name(project, workspace) == session)
            .map(|workspace| project.workspace_id(workspace))
    });
    Ok(workspace.unwrap_or(session))
}

pub fn ensure_inside_tmux() -> Result<()> {
    if !inside_tmux() {
        bail!("sesh must be run inside tmux");
    }
    Ok(())
}

/// `$TMUX` ends with the id of the session sesh runs in. Without a target, tmux would use
/// `$TMUX_PANE`, which popups don't set, and fall back to the most recently active session.
fn current_name() -> Result<String> {
    let variable = env::var("TMUX").context("sesh must be run inside tmux")?;
    let (_, id) = variable
        .rsplit_once(',')
        .context("$TMUX has no session id")?;
    let output = tmux(&["display-message", "-p", "-t", &format!("${id}"), "#S"])?;
    Ok(output.trim().to_owned())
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

/// Types each command into its pane's shell, so quitting the command leaves a shell. Focuses the
/// agent pane, or else the last pane.
fn create(name: &str, dir: &Path, windows: &[Window], prompt: Option<&str>) -> Result<()> {
    let dir = dir.to_str().context("workspace path is not valid UTF-8")?;
    let session = format!("{}:", target(name));
    let mut panes: Vec<(String, &Pane)> = Vec::new();
    for (index, window) in windows.iter().enumerate() {
        let first = panes.len();
        for pane in &window.panes {
            let agent = matches!(pane, Pane::Agent { .. });
            let env = prompt
                .filter(|_| agent)
                .map(|prompt| format!("{PROMPT_VARIABLE}={prompt}"));
            let split = panes.len() > first;
            let mut args = match (index, panes.last()) {
                (_, Some((previous, _))) if split => vec!["split-window", "-h", "-t", previous],
                (0, _) => vec!["new-session", "-d", "-s", name],
                _ => vec!["new-window", "-t", &session],
            };
            args.extend(["-c", dir, "-P", "-F", "#{pane_id}"]);
            if let Some(env) = &env {
                args.extend(["-e", env]);
            }
            let id = tmux(&args)?.trim().to_owned();
            // `new-session -e` sets the variable for the whole session, not just this pane.
            if index == 0 && !split && env.is_some() {
                tmux(&[
                    "set-environment",
                    "-t",
                    &target(name),
                    "-u",
                    PROMPT_VARIABLE,
                ])?;
            }
            panes.push((id, pane));
        }
        tmux(&["select-layout", "-t", &panes[first].0, "even-horizontal"])?;
    }
    for (id, pane) in &panes {
        let command = match (pane, prompt) {
            (Pane::Shell { command }, _) => command.as_ref(),
            (Pane::Agent { agent }, None) => Some(&agent.command),
            (Pane::Agent { agent }, Some(_)) => Some(&agent.prompt_command),
        };
        if let Some(command) = command {
            tmux(&["send-keys", "-t", id, "-l", command])?;
            tmux(&["send-keys", "-t", id, "Enter"])?;
        }
        if matches!(pane, Pane::Agent { .. }) {
            tmux(&["set-option", "-p", "-t", id, AGENT_OPTION, "1"])?;
        }
    }
    let (focus, _) = panes
        .iter()
        .find(|(_, pane)| matches!(pane, Pane::Agent { .. }))
        .or(panes.last())
        .context("the layout has no panes")?;
    tmux(&["select-window", "-t", focus])?;
    tmux(&["select-pane", "-t", focus])?;
    Ok(())
}
