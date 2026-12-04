use super::{Backend, RawSession, Session};
use crate::{
    command::{output, run_captured},
    config::{Pane, Window},
};
use anyhow::{Context, Result};
use std::{collections::HashMap, env, os::unix::process::CommandExt, path::Path, process::Command};

const PROMPT_VARIABLE: &str = "SESH_PROMPT";
const AGENT_OPTION: &str = "@sesh-agent";

pub struct Tmux;

impl Backend for Tmux {
    /// No running server means no sessions.
    fn exists(&self, name: &str) -> Result<bool> {
        let output = output(Command::new("tmux").args(["has-session", "-t", &target(name)]))?;
        Ok(output.status.success())
    }

    fn create(
        &self,
        name: &str,
        dir: &Path,
        windows: &[Window],
        prompt: Option<&str>,
    ) -> Result<()> {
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

    fn switch(&self, name: &str) -> Result<()> {
        if inside() {
            tmux(&["switch-client", "-t", &target(name)])?;
            Ok(())
        } else {
            attach(name)
        }
    }

    fn kill(&self, name: &str) -> Result<()> {
        tmux(&["kill-session", "-t", &target(name)])?;
        Ok(())
    }

    /// Asks tmux once, since the TUI does this on every refresh. Without a tmux server,
    /// `list-panes` fails and prints nothing, so there are no sessions.
    fn list(&self) -> Result<Vec<RawSession>> {
        let format = "#{session_id}\t#{session_name}\t#{session_last_attached}\t#{@sesh-agent}\t#{pane_title}";
        let output = output(Command::new("tmux").args(["list-panes", "-a", "-F", format]))?;
        let output = String::from_utf8_lossy(&output.stdout);
        let current = current_id();
        let mut sessions = HashMap::<&str, RawSession>::new();
        for line in output.lines() {
            let mut fields = line.splitn(5, '\t');
            let (Some(id), Some(name), Some(last_attached), Some(agent), Some(title)) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                continue;
            };
            let session = sessions.entry(name).or_insert_with(|| RawSession {
                name: name.to_owned(),
                current: false,
                session: Session {
                    title: None,
                    last_attached: last_attached.parse().unwrap_or(0),
                },
            });
            session.current |= current.as_deref() == Some(id);
            if agent == "1" {
                session.session.title = Some(title.to_owned());
            }
        }
        Ok(sessions.into_values().collect())
    }
}

pub fn inside() -> bool {
    env::var_os("TMUX").is_some()
}

/// `$TMUX` ends with the id of the session sesh runs in. Without a target, tmux would use
/// `$TMUX_PANE`, which popups don't set, and fall back to the most recently active session.
fn current_id() -> Option<String> {
    let variable = env::var("TMUX").ok()?;
    let (_, id) = variable.rsplit_once(',')?;
    Some(format!("${id}"))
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

/// `=` matches the name exactly rather than as a prefix.
fn target(name: &str) -> String {
    format!("={name}")
}
