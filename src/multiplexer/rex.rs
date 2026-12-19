use super::{AgentPositions, Backend, PROMPT_VARIABLE, PanePosition, RawSession, command, focus};
use crate::{
    command::{Runner, query},
    config::{Pane, Window},
};
use anyhow::{Context, Result};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, env, path::Path, process::Command};

/// Lists all sessions in one process instead of one `rex api call` per session
const LIST_SCRIPT: &str = include_str!("rex.lua");

pub struct Rex {
    shell: Option<String>,
}

impl Rex {
    pub fn new(shell: Option<String>) -> Self {
        Self { shell }
    }

    fn block(&self, pane: &Pane, dir: &str, prompt: Option<&str>) -> Value {
        let mut options = Map::new();
        options.insert("cwd".to_owned(), dir.into());
        if let Some(shell) = &self.shell {
            options.insert("shell".to_owned(), shell.as_str().into());
        }
        if let Some(prompt) = prompt.filter(|_| pane.is_agent()) {
            options.insert("env".to_owned(), json!({ PROMPT_VARIABLE: prompt }));
        }
        json!({
            "block": {
                "flavor": "com.superlogical.terminal.shell",
                "options": options,
            }
        })
    }
}

impl Backend for Rex {
    fn exists(&self, name: &str) -> Result<bool> {
        Ok(!session_ids(name)?.is_empty())
    }

    fn create(
        &self,
        runner: &Runner,
        name: &str,
        dir: &Path,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()> {
        let rex = |args: &[&str]| runner.run(Command::new("rex").args(args));
        let dir = dir.to_str().context("workspace path is not valid UTF-8")?;
        let initial_windows = windows
            .iter()
            .map(|window| {
                let blocks = window
                    .panes
                    .iter()
                    .map(|pane| self.block(pane, dir, prompt));
                json!({ "layout": columns(blocks) })
            })
            .collect::<Vec<_>>();
        let args = json!({ "label": name, "initial_windows": initial_windows }).to_string();
        let created: Created = parse(&rex(&["api", "call", "session.create", &args])?)?;
        let panes: Vec<(String, &Pane)> = created
            .initial_windows
            .into_iter()
            .flat_map(|window| window.block_ids)
            .zip(windows.iter().flat_map(|window| &window.panes))
            .collect();
        for (id, pane) in &panes {
            if let Some(command) = command(pane, prompt) {
                let data = json!({ "data": format!("{command}\r") }).to_string();
                rex(&[
                    "block",
                    "call",
                    "-s",
                    &created.session_id,
                    "-b",
                    id,
                    "write",
                    &data,
                ])?;
            }
        }
        let focus = json!({ "block_id": focus(&panes)? }).to_string();
        rex(&[
            "api",
            "call",
            "-s",
            &created.session_id,
            "session.focus_block",
            &focus,
        ])?;
        Ok(())
    }

    fn switch(&self, runner: &Runner, name: &str) -> Result<()> {
        let session_id = session_ids(name)?
            .into_iter()
            .next()
            .with_context(|| format!("no rex session named {name}"))?;
        let client = current_block()?
            .block
            .owner
            .context("no Rex app shows the terminal sesh runs in")?;
        select_session(runner, &client, &session_id)
    }

    fn kill(&self, runner: &Runner, name: &str) -> Result<()> {
        let mut ids = session_ids(name)?;
        if ids.is_empty() {
            return Ok(());
        }
        let current = current_block()?;
        if let Some(index) = ids.iter().position(|id| *id == current.session_id) {
            // Kill our own session last because it terminates the rex command
            ids[index..].rotate_left(1);
            if let Some(client) = current.block.owner
                && let Err(err) = select_previous_session(runner, &client, &current.session_id)
            {
                eprintln!("could not switch Rex sessions before closing: {err:#}");
            }
        }
        runner.run(Command::new("rex").arg("kill").args(ids))?;
        Ok(())
    }

    fn list(&self, agents: AgentPositions) -> Result<Vec<RawSession>> {
        let mut command = Command::new("rex");
        command.args(["do", "-e", LIST_SCRIPT, "--json"]);
        if let Some(PanePosition { window, pane }) = agents.repo {
            command.args([
                format!("repo_window={}", window + 1),
                format!("repo_pane={}", pane + 1),
            ]);
        }
        if let Some(PanePosition { window, pane }) = agents.dir {
            command.args([
                format!("dir_window={}", window + 1),
                format!("dir_pane={}", pane + 1),
            ]);
        }
        let output = query(&mut command)?;
        let sessions: HashMap<String, Listed> = parse(&output)?;
        Ok(sessions
            .into_values()
            .map(|listed| RawSession {
                name: listed.label,
                current: listed.current,
                repo_title: listed.repo_title,
                dir_title: listed.dir_title,
                last_attached: 0,
            })
            .collect())
    }
}

pub fn inside() -> bool {
    env::var_os("REX_BLOCK").is_some()
}

fn columns(mut blocks: impl ExactSizeIterator<Item = Value>) -> Value {
    let first = blocks
        .next()
        .expect("config validation rejects windows without panes");
    if blocks.len() == 0 {
        return first;
    }
    json!({
        "split": {
            "direction": "horizontal",
            "ratio": 1.0 / (blocks.len() + 1) as f64,
            "before": first,
            "after": columns(blocks),
        }
    })
}

fn current_block() -> Result<Inspected> {
    let block = env::var("REX_BLOCK").context("REX_BLOCK is not set")?;
    parse(&query(
        Command::new("rex").args(["block", "inspect", &block, "--json"]),
    )?)
}

fn select_session(runner: &Runner, client: &str, session_id: &str) -> Result<()> {
    let session_id = format!("session_id={session_id}");
    runner.run(Command::new("rex").args(["-C", client, "do", "session.select", &session_id]))?;
    Ok(())
}

fn select_previous_session(runner: &Runner, client: &str, current: &str) -> Result<()> {
    let previous: OptionalSessionId = query_api(
        "focus_history.reverse",
        &json!({ "not_session_id": current }),
    )?;
    if let Some(id) = previous.session_id {
        select_session(runner, client, &id)?;
    }
    Ok(())
}

/// Labels needn't be unique, so there can be several.
fn session_ids(name: &str) -> Result<Vec<String>> {
    let list: SessionList = query_api("session.list", &json!({}))?;
    Ok(list
        .sessions
        .unwrap_or_default()
        .into_iter()
        .filter(|session| session.label == name)
        .map(|session| session.session_id)
        .collect())
}

fn query_api<T: DeserializeOwned>(method: &str, args: &Value) -> Result<T> {
    parse(&query(Command::new("rex").args([
        "api",
        "call",
        method,
        &args.to_string(),
    ]))?)
}

fn parse<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).context("rex printed unexpected JSON")
}

#[derive(Deserialize)]
struct SessionList {
    sessions: Option<Vec<ListedSession>>,
}

#[derive(Deserialize)]
struct ListedSession {
    session_id: String,
    label: String,
}

#[derive(Deserialize)]
struct Created {
    session_id: String,
    initial_windows: Vec<CreatedWindow>,
}

#[derive(Deserialize)]
struct CreatedWindow {
    block_ids: Vec<String>,
}

#[derive(Deserialize)]
struct Inspected {
    session_id: String,
    block: InspectedBlock,
}

#[derive(Deserialize)]
struct OptionalSessionId {
    session_id: Option<String>,
}

#[derive(Deserialize)]
struct InspectedBlock {
    owner: Option<String>,
}

#[derive(Deserialize)]
struct Listed {
    label: String,
    current: bool,
    repo_title: Option<String>,
    dir_title: Option<String>,
}
