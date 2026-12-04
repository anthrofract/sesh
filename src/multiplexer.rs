//! The multiplexer that runs each workspace's session.

mod rex;
mod tmux;

use crate::{
    config::Window,
    error::UserError,
    project::{Project, Projects},
};
use anyhow::{Result, bail};
use rex::Rex;
use std::{collections::HashMap, path::Path};
use tmux::Tmux;

trait Backend: Sync {
    fn exists(&self, name: &str) -> Result<bool>;

    /// Starts the session in the background. Types each pane's command into its shell, so quitting
    /// the command leaves a shell, and gives the agent pane `prompt` in `SESH_PROMPT`. Focuses the
    /// agent pane, or else the last pane.
    fn create(
        &self,
        name: &str,
        dir: &Path,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()>;

    /// Attaches to the session instead when sesh runs outside the multiplexer
    fn switch(&self, name: &str) -> Result<()>;

    fn kill(&self, name: &str) -> Result<()>;

    fn list(&self) -> Result<Vec<RawSession>>;
}

struct RawSession {
    name: String,
    /// Whether sesh runs in it
    current: bool,
    session: Session,
}

#[derive(Clone, Copy)]
pub struct Multiplexer(&'static dyn Backend);

/// Outside a multiplexer, tmux, where `open` attaches to the session
impl Default for Multiplexer {
    fn default() -> Self {
        Self(&Tmux)
    }
}

impl Multiplexer {
    /// Prefers rex when tmux runs inside it
    pub fn detect() -> Option<Self> {
        if rex::inside() {
            Some(Self(&Rex))
        } else if tmux::inside() {
            Some(Self(&Tmux))
        } else {
            None
        }
    }

    /// Starts the session from `windows` if it isn't running, then switches to it.
    pub fn open(self, project: &Project, workspace: &str, windows: &[Window]) -> Result<()> {
        let name = name(project, workspace);
        if !self.0.exists(&name)? {
            self.0
                .create(&name, &project.workspace_path(workspace)?, windows, None)?;
        }
        self.0.switch(&name)
    }

    /// Starts the session from `windows` in the background, giving the agent `prompt`.
    pub fn start(
        self,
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

    pub fn close(self, project: &Project, workspace: &str) -> Result<bool> {
        let name = name(project, workspace);
        let running = self.0.exists(&name)?;
        if running {
            self.0.kill(&name)?;
        }
        Ok(running)
    }

    /// Closes the session sesh runs in last, so the others still close.
    pub fn close_all(self, project: &Project) -> Result<usize> {
        let current = self
            .0
            .list()?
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

    pub fn sessions(self, projects: &Projects) -> Result<Sessions> {
        let mut current = String::new();
        let mut sessions = HashMap::new();
        for raw in self.0.list()? {
            if raw.current {
                current = workspace_id(projects, &raw.name);
            }
            sessions.insert(raw.name, raw.session);
        }
        let mut running = HashMap::new();
        for project in projects.list() {
            for workspace in project.workspaces() {
                if let Some(session) = sessions.remove(&name(project, workspace)) {
                    running.insert(project.workspace_id(workspace), session);
                }
            }
        }
        Ok(Sessions { running, current })
    }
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
