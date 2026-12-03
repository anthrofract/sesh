//! The tmux session of each workspace.

use crate::{
    command::run_captured,
    config::{Pane, Window},
    error::UserError,
    project::{Project, Projects},
};
use anyhow::{Context, Result, bail};
use std::{collections::HashMap, env, os::unix::process::CommandExt, path::Path, process::Command};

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

pub struct Sessions {
    pub running: HashMap<String, Session>,
    /// The workspace id of the session sesh runs in, or tmux's name for it if it belongs to no
    /// workspace. Empty outside tmux.
    pub current: String,
}

pub struct Session {
    /// The title of the agent pane, if there is one.
    pub title: Option<String>,
    /// Unix time the session was last attached, or 0 if it never was.
    pub last_attached: u64,
}

/// Asks tmux once, since the TUI does this on every refresh. Without a tmux server, `list-panes`
/// fails and prints nothing, so there are no sessions.
pub fn sessions(projects: &Projects) -> Result<Sessions> {
    let format =
        "#{session_id}\t#{session_name}\t#{session_last_attached}\t#{@sesh-agent}\t#{pane_title}";
    let output = Command::new("tmux")
        .args(["list-panes", "-a", "-F", format])
        .output()
        .context("failed to run tmux")?;
    let output = String::from_utf8_lossy(&output.stdout);
    let panes: Vec<_> = output
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(5, '\t');
            Some((
                fields.next()?,
                fields.next()?,
                fields.next()?,
                fields.next()?,
                fields.next()?,
            ))
        })
        .collect();
    let mut sessions = panes.iter().fold(
        HashMap::<&str, Session>::new(),
        |mut sessions, (_, session, last_attached, agent, title)| {
            let entry = sessions.entry(session).or_insert_with(|| Session {
                title: None,
                last_attached: last_attached.parse().unwrap_or(0),
            });
            if *agent == "1" {
                entry.title = Some((*title).to_owned());
            }
            sessions
        },
    );
    let current_id = current_id();
    let current = panes
        .iter()
        .find(|(id, ..)| Some(*id) == current_id.as_deref())
        .map(|(_, session, ..)| workspace_id(projects, session))
        .unwrap_or_default();
    let mut running = HashMap::new();
    for project in projects.list() {
        for workspace in project.workspaces() {
            if let Some(session) = sessions.remove(name(project, workspace).as_str()) {
                running.insert(project.workspace_id(workspace), session);
            }
        }
    }
    Ok(Sessions { running, current })
}

/// The id of the workspace whose session is named `session`, or else `session`.
fn workspace_id(projects: &Projects, session: &str) -> String {
    let workspace = projects.list().iter().find_map(|project| {
        project
            .workspaces()
            .iter()
            .find(|workspace| name(project, workspace) == session)
            .map(|workspace| project.workspace_id(workspace))
    });
    workspace.unwrap_or_else(|| session.to_owned())
}

pub fn ensure_inside_tmux() -> Result<()> {
    if !inside_tmux() {
        bail!("sesh must be run inside tmux");
    }
    Ok(())
}

/// `$TMUX` ends with the id of the session sesh runs in. Without a target, tmux would use
/// `$TMUX_PANE`, which popups don't set, and fall back to the most recently active session.
fn current_id() -> Option<String> {
    let variable = env::var("TMUX").ok()?;
    let (_, id) = variable.rsplit_once(',')?;
    Some(format!("${id}"))
}

fn current_name() -> Result<String> {
    let id = current_id().context("sesh must be run inside tmux")?;
    let output = tmux(&["display-message", "-p", "-t", &id, "#S"])?;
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
