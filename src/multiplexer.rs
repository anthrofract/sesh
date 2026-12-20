//! The multiplexer that runs each workspace's session.

mod rex;
mod tern;
mod tmux;

use crate::{
    command::Runner,
    config::{Pane, Window},
    error::UserError,
    project::{Project, Projects},
};
use anyhow::{Context, Result, bail};
use rex::Rex;
use serde::Deserialize;
use serde_json::Value;
use std::{borrow::Cow, collections::HashMap, path::Path};
use tern::Tern;
use tmux::Tmux;

const PROMPT_VARIABLE: &str = "SESH_PROMPT";

/// tmux and Tern pass the prompt as a single assignment; Rex embeds it in a window layout.
pub(crate) fn display_arg(arg: &str) -> Cow<'_, str> {
    if arg.starts_with("SESH_PROMPT=") {
        return Cow::Borrowed("SESH_PROMPT=<redacted>");
    }
    if arg.starts_with('{') && arg.contains(r#""SESH_PROMPT""#) {
        let Ok(mut layout) = serde_json::from_str::<Value>(arg) else {
            return Cow::Borrowed("<redacted>");
        };
        redact_prompts(&mut layout);
        return Cow::Owned(layout.to_string());
    }
    Cow::Borrowed(arg)
}

fn redact_prompts(value: &mut Value) {
    match value {
        Value::Object(fields) => {
            for (key, value) in fields {
                if key == PROMPT_VARIABLE {
                    *value = "<redacted>".into();
                } else {
                    redact_prompts(value);
                }
            }
        }
        Value::Array(items) => items.iter_mut().for_each(redact_prompts),
        _ => {}
    }
}

trait Backend: Send {
    fn exists(&self, name: &str) -> Result<bool>;

    /// Starts the session in the background, typing each pane's command into its shell
    fn create(
        &self,
        runner: &Runner,
        name: &str,
        dir: &Path,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()>;

    fn switch(&self, runner: &Runner, name: &str) -> Result<()>;

    fn kill(&self, runner: &Runner, name: &str) -> Result<()>;

    /// List all sessions, including panes only in the requested windows
    fn list(&self, windows: &[usize]) -> Result<Vec<RawSession>>;
}

#[derive(Deserialize)]
struct RawSession {
    name: String,
    /// Whether sesh runs in it
    current: bool,
    #[serde(default)]
    panes: Vec<RawPane>,
    /// Unix time the session was last attached, or 0 if it never was
    #[serde(default)]
    last_attached: u64,
}

#[derive(Deserialize)]
struct RawPane {
    window: usize,
    process: String,
    title: String,
}

#[derive(Clone, Copy)]
struct Agent<'a> {
    window: usize,
    process: &'a str,
}

impl Agent<'_> {
    fn title(self, panes: Vec<RawPane>) -> Option<String> {
        panes
            .into_iter()
            .find(|pane| {
                pane.window == self.window && pane.process == self.process && !pane.title.is_empty()
            })
            .map(|pane| pane.title)
    }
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
        if let Some(pane) = tern::current_pane() {
            Some(Self(Box::new(Tern { pane, shell })))
        } else if rex::inside() {
            Some(Self(Box::new(Rex::new(shell))))
        } else if tmux::inside() {
            Some(Self(Box::new(Tmux)))
        } else {
            None
        }
    }

    /// Creates the session if it isn't running, then switches to it.
    pub fn open(
        &self,
        runner: &Runner,
        project: &Project,
        workspace: &str,
        windows: &[Window],
    ) -> Result<()> {
        let name = name(project, workspace);
        if !self.0.exists(&name)? {
            let dir = project.workspace_path(workspace)?;
            self.0.create(runner, &name, &dir, windows, None)?;
        }
        self.0.switch(runner, &name)
    }

    /// Creates the session in the background, giving the agent `prompt`.
    pub fn start(
        &self,
        runner: &Runner,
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
        let dir = project.workspace_path(workspace)?;
        self.0.create(runner, &name, &dir, windows, prompt)
    }

    pub fn close(&self, runner: &Runner, project: &Project, workspace: &str) -> Result<bool> {
        let name = name(project, workspace);
        let running = self.0.exists(&name)?;
        if running {
            self.0.kill(runner, &name)?;
        }
        Ok(running)
    }

    /// Closes the session sesh runs in last, so the others still close.
    pub fn close_all(&self, runner: &Runner, project: &Project) -> Result<()> {
        let current = self
            .0
            .list(&[])?
            .into_iter()
            .find(|session| session.current)
            .map(|session| session.name);
        let (current, others): (Vec<_>, Vec<_>) = project
            .workspaces()
            .iter()
            .partition(|workspace| current.as_deref() == Some(name(project, workspace).as_str()));
        for workspace in others.into_iter().chain(current) {
            self.close(runner, project, workspace)?;
        }
        Ok(())
    }

    pub fn sessions(
        &self,
        projects: &Projects,
        repo_windows: &[Window],
        dir_windows: &[Window],
    ) -> Result<Sessions> {
        let repo = configured_agent(repo_windows);
        let dir = configured_agent(dir_windows);
        let mut windows: Vec<_> = [repo, dir]
            .into_iter()
            .flatten()
            .map(|a| a.window)
            .collect();
        windows.dedup();
        let mut current = String::new();
        let mut sessions = HashMap::new();
        for raw in self.0.list(&windows)? {
            if raw.current {
                current = workspace_id(projects, &raw.name);
            }
            sessions.insert(raw.name, (raw.panes, raw.last_attached));
        }
        let mut running = HashMap::new();
        for project in projects.list() {
            let agent = if project.is_repo() { repo } else { dir };
            for workspace in project.workspaces() {
                if let Some((panes, last_attached)) = sessions.remove(&name(project, workspace)) {
                    let title = agent.and_then(|agent| agent.title(panes));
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

fn configured_agent(windows: &[Window]) -> Option<Agent<'_>> {
    for (window, layout) in windows.iter().enumerate() {
        for pane in &layout.panes {
            if let Pane::Agent { agent } = pane {
                return Some(Agent {
                    window,
                    process: &agent.process,
                });
            }
        }
    }
    None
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_the_first_titled_agent_in_the_configured_window() {
        let agent = Agent {
            window: 1,
            process: "omp",
        };
        let pane = |window, process: &str, title: &str| RawPane {
            window,
            process: process.into(),
            title: title.into(),
        };
        let panes = vec![
            pane(0, "omp", "other window"),
            pane(1, "nu", "directory"),
            pane(1, "omp", ""),
            pane(1, "omp", "first"),
            pane(1, "omp", "second"),
        ];
        assert_eq!(agent.title(panes).as_deref(), Some("first"));
        assert_eq!(agent.title(vec![pane(1, "omp-helper", "stale")]), None);
    }

    #[test]
    fn hides_the_entire_tmux_assignment_but_not_shell_references() {
        assert_eq!(
            display_arg("SESH_PROMPT=first\n\"second\" = third"),
            "SESH_PROMPT=<redacted>"
        );
        let command = r#"agent "$SESH_PROMPT""#;
        assert_eq!(display_arg(command), command);
    }

    #[test]
    fn hides_escaped_prompts_in_nested_rex_layouts() {
        let args = serde_json::json!({
            "initial_windows": [
                {"layout": {"split": {"after": {"block": {"options": {
                    "env": {"SESH_PROMPT": "first\n\"},\\second", "OTHER": "visible"}
                }}}}}}
            ],
            "label": "project/default"
        });
        let displayed = display_arg(&args.to_string()).into_owned();
        let mut expected = args;
        expected["initial_windows"][0]["layout"]["split"]["after"]["block"]["options"]["env"]["SESH_PROMPT"] =
            "<redacted>".into();
        assert_eq!(serde_json::from_str::<Value>(&displayed).unwrap(), expected);
    }
}
