use super::{AgentPositions, Backend, PROMPT_VARIABLE, PanePosition, RawSession, command};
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

    fn list(&self, agents: AgentPositions) -> Result<Vec<RawSession>> {
        Ok(sessions()?
            .into_iter()
            .map(|session| session.raw(self.pane, agents))
            .collect())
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

fn sessions() -> Result<Vec<Session>> {
    let list: SessionList = parse(&query(Command::new("tern").args(["ls", "--json"]))?)?;
    Ok(list.sessions)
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
    fn block(&self, position: PanePosition) -> Option<&Block> {
        self.tabs.get(position.window)?.blocks.get(position.pane)
    }

    fn contains(&self, pane: u64) -> bool {
        self.tabs
            .iter()
            .flat_map(|tab| &tab.blocks)
            .any(|block| block.id == pane)
    }

    fn raw(self, pane: u64, agents: AgentPositions) -> RawSession {
        let title = |position| self.block(position)?.title.clone();
        RawSession {
            current: self.contains(pane),
            repo_title: agents.repo.and_then(title),
            dir_title: agents.dir.and_then(title),
            name: self.name,
            last_attached: 0,
        }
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
    fn recognizes_a_background_pane_and_reads_titles_by_layout_position() {
        let session: Session = parse(
            r#"{
            "id": 1, "name": "app/default", "shown": false,
            "tabs": [
                {"blocks": [{"id": 3, "title": "editor"}]},
                {"blocks": [
                    {"id": 4294967297, "title": "shell", "focused": true},
                    {"id": 4294967299, "title": "agent", "focused": false}
                ]}
            ]
        }"#,
        )
        .unwrap();
        let agents = AgentPositions {
            repo: Some(PanePosition { window: 1, pane: 1 }),
            dir: Some(PanePosition { window: 0, pane: 1 }),
        };
        let raw = session.raw(4294967299, agents);
        assert!(raw.current);
        assert_eq!(raw.repo_title.as_deref(), Some("agent"));
        assert_eq!(raw.dir_title, None);
    }
}
