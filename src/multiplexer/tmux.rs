use super::{Backend, PROMPT_VARIABLE, RawPane, RawSession, command, focus};
use crate::{
    command::{Runner, checked_stdout, output, query},
    config::{Pane, Window},
};
use anyhow::{Context, Result};
use std::{collections::HashMap, env, os::unix::process::CommandExt, path::Path, process::Command};

pub enum Tmux {
    Outside,
    Session(String),
    Client(String),
}

impl Tmux {
    pub fn new(id: String, tui: bool) -> Result<Self> {
        // A popup follows its client across session changes. CLI commands belong to their pane.
        if tui {
            Ok(Self::Client(client_for(&id)?))
        } else {
            Ok(Self::Session(id))
        }
    }
}

/// When clients share a session, prefer the one that most recently sent input
fn client_for(id: &str) -> Result<String> {
    let clients = query(Command::new("tmux").args([
        "list-clients",
        "-t",
        id,
        "-O",
        "activity",
        "-F",
        "#{client_name}",
    ]))?;
    clients
        .lines()
        .next()
        .map(str::to_owned)
        .context("No tmux client attached to the current session")
}

impl Backend for Tmux {
    /// No running server means no sessions.
    fn exists(&self, name: &str) -> Result<bool> {
        let output = output(Command::new("tmux").args(["has-session", "-t", &target(name)]))?;
        Ok(output.status.success())
    }

    fn create(
        &self,
        runner: &Runner,
        name: &str,
        dir: &Path,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()> {
        let tmux = |args: &[&str]| runner.run(Command::new("tmux").args(args));
        let dir = dir.to_str().context("workspace path is not valid UTF-8")?;
        let session = format!("{}:", target(name));
        let mut panes: Vec<(String, &Pane)> = Vec::new();
        for (index, window) in windows.iter().enumerate() {
            let first = panes.len();
            for pane in &window.panes {
                let env = prompt
                    .filter(|_| pane.is_agent())
                    .map(|prompt| format!("{PROMPT_VARIABLE}={prompt}"));
                let split = panes.len() > first;
                let mut args = match (index, panes.last()) {
                    (_, Some((previous, _))) if split => {
                        vec!["split-window", "-h", "-t", previous]
                    }
                    (0, _) => vec!["new-session", "-d", "-s", name],
                    _ => vec!["new-window", "-t", &session],
                };
                args.extend(["-c", dir, "-P", "-F", "#{pane_id}"]);
                if let Some(env) = &env {
                    args.extend(["-e", env]);
                }
                let id = tmux(&args)?.trim().to_owned();
                // `new-session -e` sets the variable for the whole session, not just this pane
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
            if let Some(command) = command(pane, prompt) {
                tmux(&["send-keys", "-t", id, "-l", command])?;
                tmux(&["send-keys", "-t", id, "Enter"])?;
            }
        }
        let focus = focus(&panes)?;
        tmux(&["select-window", "-t", focus])?;
        tmux(&["select-pane", "-t", focus])?;
        Ok(())
    }

    fn switch(&self, runner: &Runner, name: &str) -> Result<()> {
        let client = match self {
            Self::Outside => return attach(name),
            Self::Session(id) => &client_for(id)?,
            Self::Client(client) => client,
        };
        runner.run(Command::new("tmux").args([
            "switch-client",
            "-c",
            client,
            "-t",
            &target(name),
        ]))?;
        Ok(())
    }

    fn kill(&self, runner: &Runner, name: &str) -> Result<()> {
        runner.run(Command::new("tmux").args(["kill-session", "-t", &target(name)]))?;
        Ok(())
    }

    /// Asks tmux once, since the TUI does this on every refresh.
    fn list(&self, windows: &[usize]) -> Result<Vec<RawSession>> {
        let format = "#{session_id}\t#{session_attached_list}\t#{session_name}\t#{session_last_attached}\t#{window_id}\t#{pane_current_command}\t#{pane_title}";
        let mut command = Command::new("tmux");
        command.args(["list-panes", "-a", "-F", format]);
        let output = output(&mut command)?;
        // Outside tmux there may be no server yet. Inside, a failed listing must
        // never be mistaken for an unmanaged session.
        if !output.status.success() && matches!(self, Self::Outside) {
            let error = String::from_utf8_lossy(&output.stderr);
            if error.starts_with("no server running on ")
                || (error.starts_with("error connecting to ")
                    && error.trim_end().ends_with("(No such file or directory)"))
            {
                return Ok(Vec::new());
            }
        }
        let output = checked_stdout(&command, output)?;
        let mut sessions = HashMap::<&str, RawSession>::new();
        // Count windows in layout order, independent of tmux's base index and gaps
        let mut previous = None;
        let mut index = 0;
        for line in output.lines() {
            let mut fields = line.splitn(7, '\t');
            let [
                Some(id),
                Some(clients),
                Some(name),
                Some(last_attached),
                Some(window),
                Some(process),
                Some(title),
            ] = std::array::from_fn(|_| fields.next())
            else {
                continue;
            };
            index = match previous {
                Some((session, last)) if session == id => index + usize::from(last != window),
                _ => 0,
            };
            previous = Some((id, window));
            let session = sessions.entry(name).or_insert_with(|| RawSession {
                name: name.to_owned(),
                current: match self {
                    Self::Outside => false,
                    Self::Session(session) => session == id,
                    Self::Client(client) => clients.split(',').any(|name| name == client),
                },
                panes: Vec::new(),
                last_attached: last_attached.parse().unwrap_or(0),
            });
            if windows.contains(&index) {
                session.panes.push(RawPane {
                    window: index,
                    process: process.to_owned(),
                    title: title.to_owned(),
                });
            }
        }
        Ok(sessions.into_values().collect())
    }
}

/// `$TMUX` ends with the ID of the launching session, even in popups without `$TMUX_PANE`
pub fn current_id() -> Option<String> {
    let variable = env::var("TMUX").ok()?;
    let (_, id) = variable.rsplit_once(',')?;
    Some(format!("${id}"))
}

/// Only returns if tmux fails, so detaching drops you back in the shell.
fn attach(name: &str) -> Result<()> {
    let err = Command::new("tmux")
        .args(["attach-session", "-t", &target(name)])
        .exec();
    Err(err).context("failed to run tmux")
}

/// `=` matches the name exactly rather than as a prefix.
fn target(name: &str) -> String {
    format!("={name}")
}
