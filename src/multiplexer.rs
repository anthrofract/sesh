//! The multiplexer that runs each workspace's session.

mod rex;
mod tmux;

use crate::{
    config::{Pane, Window},
    error::UserError,
    project::{Project, Projects},
};
use anyhow::{Context, Result, bail};
use rex::Rex;
use std::{collections::HashMap, path::Path};
use tmux::Tmux;

const PROMPT_VARIABLE: &str = "SESH_PROMPT";

trait Backend {
    fn exists(&self, name: &str) -> Result<bool>;

    /// Starts the session in the background, typing each pane's command into its shell
    fn create(
        &self,
        name: &str,
        dir: &Path,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()>;

    fn switch(&self, name: &str) -> Result<()>;

    fn kill(&self, name: &str) -> Result<()>;

    /// `agents` are the agent pane positions whose titles to read
    fn list(&self, agents: AgentPositions) -> Result<Vec<RawSession>>;
}

struct RawSession {
    name: String,
    /// Whether sesh runs in it
    current: bool,
    repo_title: Option<String>,
    dir_title: Option<String>,
    /// Unix time the session was last attached, or 0 if it never was
    last_attached: u64,
}

#[derive(Clone, Copy, Default)]
struct AgentPositions {
    repo: Option<PanePosition>,
    dir: Option<PanePosition>,
}

/// A pane's window, and its place in that window, both counted from 0
#[derive(Clone, Copy, PartialEq)]
struct PanePosition {
    window: usize,
    pane: usize,
}

pub struct Multiplexer(Box<dyn Backend>);

/// tmux, for running outside a multiplexer
impl Default for Multiplexer {
    fn default() -> Self {
        Self(Box::new(Tmux))
    }
}

impl Multiplexer {
    /// Detects the multiplexer sesh runs in
    pub fn detect(shell: Option<String>) -> Option<Self> {
        if rex::inside() {
            Some(Self(Box::new(Rex::new(shell))))
        } else if tmux::inside() {
            Some(Self(Box::new(Tmux)))
        } else {
            None
        }
    }

    /// Creates the session if it isn't running, then switches to it.
    pub fn open(&self, project: &Project, workspace: &str, windows: &[Window]) -> Result<()> {
        let name = name(project, workspace);
        if !self.0.exists(&name)? {
            self.0
                .create(&name, &project.workspace_path(workspace)?, windows, None)?;
        }
        self.0.switch(&name)
    }

    /// Creates the session in the background, giving the agent `prompt`.
    pub fn start(
        &self,
        project: &Project,
        workspace: &str,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()> {
        let name = name(project, workspace);
        if self.0.exists(&name)? {
            let id = project.workspace_id(workspace);
            bail!(UserError(format!("Session '{id}' is already running.")));
        }
        self.0
            .create(&name, &project.workspace_path(workspace)?, windows, prompt)
    }

    pub fn close(&self, project: &Project, workspace: &str) -> Result<bool> {
        let name = name(project, workspace);
        let running = self.0.exists(&name)?;
        if running {
            self.0.kill(&name)?;
        }
        Ok(running)
    }

    /// Closes the session sesh runs in last, so the others still close.
    pub fn close_all(&self, project: &Project) -> Result<usize> {
        let current = self
            .0
            .list(AgentPositions::default())?
            .into_iter()
            .find(|session| session.current)
            .map(|session| session.name);
        let (current, others): (Vec<_>, Vec<_>) = project
            .workspaces()
            .iter()
            .partition(|workspace| current.as_deref() == Some(name(project, workspace).as_str()));
        let closed = others
            .into_iter()
            .chain(current)
            .map(|workspace| self.close(project, workspace))
            .collect::<Result<Vec<_>>>()?;
        Ok(closed.into_iter().filter(|closed| *closed).count())
    }

    pub fn sessions(
        &self,
        projects: &Projects,
        repo_windows: &[Window],
        dir_windows: &[Window],
    ) -> Result<Sessions> {
        let agents = AgentPositions {
            repo: agent_position(repo_windows),
            dir: agent_position(dir_windows),
        };
        let mut current = String::new();
        let mut sessions = HashMap::new();
        for raw in self.0.list(agents)? {
            if raw.current {
                current = workspace_id(projects, &raw.name);
            }
            sessions.insert(raw.name, (raw.repo_title, raw.dir_title, raw.last_attached));
        }
        let mut running = HashMap::new();
        for project in projects.list() {
            for workspace in project.workspaces() {
                if let Some((repo_title, dir_title, last_attached)) =
                    sessions.remove(&name(project, workspace))
                {
                    let title = if project.is_repo() {
                        repo_title
                    } else {
                        dir_title
                    };
                    running.insert(
                        project.workspace_id(workspace),
                        Session {
                            title,
                            last_attached,
                        },
                    );
                }
            }
        }
        Ok(Sessions { running, current })
    }
}

/// What to type into `pane`'s shell
fn command<'a>(pane: &'a Pane, prompt: Option<&str>) -> Option<&'a str> {
    match (pane, prompt) {
        (Pane::Shell { command }, _) => command.as_deref(),
        (Pane::Agent { agent }, None) => Some(&agent.command),
        (Pane::Agent { agent }, Some(_)) => Some(&agent.prompt_command),
    }
}

/// The agent pane, or else the last pane
fn focus<'a>(panes: &'a [(String, &Pane)]) -> Result<&'a str> {
    panes
        .iter()
        .find(|(_, pane)| pane.is_agent())
        .or(panes.last())
        .map(|(id, _)| id.as_str())
        .context("the layout has no panes")
}

/// Where the agent pane is in the configured layout
fn agent_position(windows: &[Window]) -> Option<PanePosition> {
    windows.iter().enumerate().find_map(|(index, window)| {
        let pane = window.panes.iter().position(Pane::is_agent)?;
        Some(PanePosition {
            window: index,
            pane,
        })
    })
}

pub struct Sessions {
    pub running: HashMap<String, Session>,
    /// The workspace id of the session sesh runs in, or the multiplexer's name for it if it
    /// belongs to no workspace. Empty outside a multiplexer.
    pub current: String,
}

pub struct Session {
    /// The title of the agent pane, if there is one.
    pub title: Option<String>,
    /// Unix time the session was last attached, or 0 if it never was.
    pub last_attached: u64,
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

/// `<project>/<workspace>`, with `_` replacing `.`, `:` and `$`, which tmux can't target.
fn name(project: &Project, workspace: &str) -> String {
    project
        .workspace_id(workspace)
        .replace(['.', ':', '$'], "_")
}
