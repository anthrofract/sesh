use super::{Backend, PROMPT_VARIABLE, RawPane, RawSession, command};
use crate::{
    command::{Runner, query},
    config::{Pane, Window},
};
use anyhow::{Context, Result};
use serde::{Deserialize, de::DeserializeOwned};
use std::{env, path::Path, process::Command};

pub struct Tern {
    pub pane: u64,
    pub shell: Option<String>,
}

pub fn current_pane() -> Option<u64> {
    env::var("TERN_PANE").ok()?.parse().ok()
}

impl Backend for Tern {
    fn exists(&self, name: &str) -> Result<bool> {
        Ok(!named(name)?.is_empty())
    }

    fn create(
        &self,
        runner: &Runner,
        name: &str,
        dir: &Path,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()> {
        let launch = |args: &[&str], pane: &Pane| -> Result<Created> {
            let mut tern = Command::new("tern");
            tern.args(args).args(["--json", "--cwd"]).arg(dir);
            if let Some(prompt) = prompt.filter(|_| pane.is_agent()) {
                tern.args(["--", "env"])
                    .arg(format!("{PROMPT_VARIABLE}={prompt}"));
                if let Some(shell) = &self.shell {
                    tern.arg(shell);
                } else {
                    tern.arg(env::var_os("SHELL").context("SHELL is not set")?);
                }
            } else if let Some(shell) = &self.shell {
                tern.args(["--", shell]);
            }
            let created: Created = parse(&runner.run(&mut tern)?)?;
            if let Some(command) = command(pane, prompt) {
                runner.run(Command::new("tern").args([
                    "run",
                    &created.block.to_string(),
                    "--",
                    command,
                ]))?;
            }
            Ok(created)
        };

        let mut session: Option<String> = None;
        for window in windows {
            let first = match &session {
                Some(id) => launch(&["new", "tab", id], &window.panes[0])?,
                None => launch(&["new", "session", name], &window.panes[0])?,
            };
            session.get_or_insert_with(|| first.session.to_string());
            let mut block = first.block;
            for pane in &window.panes[1..] {
                block = launch(&["split", &block.to_string(), "right"], pane)?.block;
            }
        }
        Ok(())
    }

    fn switch(&self, runner: &Runner, name: &str) -> Result<()> {
        let sessions = named(name)?;
        let session = sessions
            .first()
            .with_context(|| format!("no Tern session named {name}"))?;
        let target = format!("{}/@focused", session.id);
        runner.run(Command::new("tern").args(["focus", &target]))?;
        Ok(())
    }

    fn kill(&self, runner: &Runner, name: &str) -> Result<()> {
        let mut matching = named(name)?;
        matching.sort_by_key(|session| session.contains(self.pane));
        for session in matching {
            runner.run(Command::new("tern").args(["kill", "session", &session.id.to_string()]))?;
        }
        Ok(())
    }

    fn list(&self, windows: &[usize]) -> Result<Vec<RawSession>> {
        sessions()?
            .into_iter()
            .map(|session| session.raw(self.pane, windows))
            .collect()
    }
}

fn named(name: &str) -> Result<Vec<Session>> {
    let mut matching = sessions()?;
    matching.retain(|session| session.name == name);
    Ok(matching)
}

fn parse<T: DeserializeOwned>(text: &str) -> Result<T> {
    serde_json::from_str(text).context("tern printed unexpected JSON")
}

fn parse_sessions(text: &str) -> Result<Vec<Session>> {
    let list: SessionList = parse(text)?;
    Ok(list
        .sessions
        .into_iter()
        .filter(|session| !session.tabs.is_empty())
        .collect())
}

fn sessions() -> Result<Vec<Session>> {
    parse_sessions(&query(Command::new("tern").args(["ls", "--json"]))?)
}

// `ls` and `inspect` only report the program used to launch the block.
fn process(id: u64) -> Result<ProcessInfo> {
    match query(Command::new("tern").args(["process", &id.to_string(), "--json"])) {
        Ok(text) => parse(&text),
        // The block may have closed since `ls`.
        Err(_) if !sessions()?.iter().any(|session| session.contains(id)) => {
            Ok(ProcessInfo { foreground: None })
        }
        Err(error) => Err(error),
    }
}

#[derive(Deserialize)]
struct ProcessInfo {
    foreground: Option<Process>,
}

#[derive(Deserialize)]
struct Process {
    name: String,
}

#[derive(Deserialize)]
struct Created {
    session: u64,
    block: u64,
}

#[derive(Deserialize)]
struct SessionList {
    sessions: Vec<Session>,
}

#[derive(Deserialize)]
struct Session {
    id: u64,
    name: String,
    tabs: Vec<Tab>,
}

impl Session {
    fn contains(&self, pane: u64) -> bool {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.blocks)
            .any(|block| block.id == pane)
    }

    fn raw(self, current: u64, windows: &[usize]) -> Result<RawSession> {
        let mut raw = RawSession {
            current: self.contains(current),
            name: self.name,
            panes: Vec::new(),
            last_attached: 0,
        };
        for (window, tab) in self.tabs.into_iter().enumerate() {
            if !windows.contains(&window) {
                continue;
            }
            for block in tab.blocks {
                if let Some(title) = block.title.filter(|title| !title.is_empty())
                    && let Some(foreground) = process(block.id)?.foreground
                {
                    raw.panes.push(RawPane {
                        window,
                        process: foreground.name,
                        title,
                    });
                }
            }
        }
        Ok(raw)
    }
}

#[derive(Deserialize)]
struct Tab {
    blocks: Vec<Block>,
}

#[derive(Deserialize)]
struct Block {
    id: u64,
    title: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_a_background_pane_outside_the_agent_window() {
        let session: Session = parse(
            r#"{"id":1,"name":"app/default","tabs":[
                {"blocks":[{"id":3}]},
                {"blocks":[{"id":4294967299,"focused":false}]}
            ]}"#,
        )
        .unwrap();
        assert!(session.raw(4294967299, &[0]).unwrap().current);
    }

    #[test]
    fn ignores_empty_sessions() {
        let sessions = parse_sessions(
            r#"{"sessions":[
                {"id":1,"name":"configs/default","tabs":[]},
                {"id":2,"name":"configs/default","tabs":[{"blocks":[{"id":3}]}]}
            ]}"#,
        )
        .unwrap();
        assert_eq!(sessions.len(), 1);
        assert_eq!(sessions[0].id, 2);
    }
}
