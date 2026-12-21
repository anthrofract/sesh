//! The multiplexer that runs each task or repo default session

mod rex;
mod tern;
mod tmux;

use crate::{
    command::Runner,
    config::{Pane, Window},
    error::UserError,
};
use anyhow::{Result, bail};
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

impl Multiplexer {
    /// Detects the multiplexer sesh runs in
    pub fn detect(shell: Option<String>, tui: bool) -> Result<Self> {
        Ok(Self(if let Some(pane) = tern::current_pane() {
            Box::new(Tern { pane, shell })
        } else if rex::inside() {
            Box::new(Rex::new(shell))
        } else if let Some(id) = tmux::current_id() {
            Box::new(Tmux::new(id, tui)?)
        } else if tui {
            bail!(UserError(
                "sesh tui must be run inside Tern, rex, or tmux".to_owned()
            ));
        } else {
            Box::new(Tmux::Outside)
        }))
    }

    /// Creates the session if it isn't running, then switches to it
    pub fn open(&self, runner: &Runner, id: &str, dir: &Path, windows: &[Window]) -> Result<()> {
        let name = session_name(id);
        if !self.0.exists(&name)? {
            self.0.create(runner, &name, dir, windows, None)?;
        }
        self.0.switch(runner, &name)
    }

    /// Creates the session in the background, giving the agent `prompt`
    pub fn start(
        &self,
        runner: &Runner,
        id: &str,
        dir: &Path,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()> {
        let name = session_name(id);
        if self.0.exists(&name)? {
            bail!(UserError(format!("Session '{id}' is already running.")));
        }
        self.0.create(runner, &name, dir, windows, prompt)
    }

    pub fn close(&self, runner: &Runner, id: &str) -> Result<bool> {
        let name = session_name(id);
        let running = self.0.exists(&name)?;
        if running {
            self.0.kill(runner, &name)?;
        }
        Ok(running)
    }

    pub fn sessions<'a>(
        &self,
        tasks: impl Iterator<Item = &'a str>,
        repos: impl Iterator<Item = &'a str>,
        task_windows: &[Window],
        repo_windows: &[Window],
    ) -> Result<Sessions> {
        let task_agent = configured_agent(task_windows);
        let repo_agent = configured_agent(repo_windows);
        let windows: &[usize] = match (task_agent, repo_agent) {
            (Some(task), Some(repo)) if task.window != repo.window => &[task.window, repo.window],
            (Some(agent), _) | (_, Some(agent)) => &[agent.window],
            (None, None) => &[],
        };
        let mut raw_current = None;
        let mut sessions = HashMap::new();
        for raw in self.0.list(windows)? {
            if raw.current {
                raw_current = Some(raw.name.clone());
            }
            sessions.insert(raw.name, (raw.panes, raw.last_attached));
        }
        let mut current = None;
        let mut running = HashMap::new();
        let ids = tasks
            .map(|id| (id, task_agent))
            .chain(repos.map(|id| (id, repo_agent)));
        for (id, agent) in ids {
            let name = session_name(id);
            if raw_current.as_deref() == Some(name.as_str()) {
                current = Some(id.to_owned());
            }
            if let Some((panes, last_attached)) = sessions.remove(&name) {
                let title = agent.and_then(|agent| agent.title(panes));
                running.insert(
                    id.to_owned(),
                    Session {
                        title,
                        last_attached,
                    },
                );
            }
        }
        Ok(Sessions {
            running,
            current_managed: current.is_some(),
            current: current.or(raw_current).unwrap_or_default(),
        })
    }
}

/// What to type into `pane`'s shell
fn command<'a>(pane: &'a Pane, prompt: Option<&str>) -> Option<&'a str> {
    match (pane, prompt) {
        (Pane::Shell { command }, _) => command.as_deref(),
        (Pane::Agent { agent }, None) => agent.command.as_deref(),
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
        .ok_or_else(|| UserError("The layout has no panes.".to_owned()).into())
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
    /// The current task or repo name, or the raw session name if unrelated. Empty outside a multiplexer.
    pub current: String,
    /// Only a match against the multiplexer's normalized session name identifies a managed session.
    pub current_managed: bool,
}

pub struct Session {
    /// The title of the agent pane, if there is one.
    pub title: Option<String>,
    /// Unix time the session was last attached, or 0 if it never was.
    pub last_attached: u64,
}

/// Replace characters tmux can't target
pub(crate) fn session_name(id: &str) -> String {
    id.replace(['.', ':', '$'], "_")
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
