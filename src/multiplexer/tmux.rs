use super::{AgentPositions, Backend, PROMPT_VARIABLE, PanePosition, RawSession, command, focus};
use crate::{
    command::{Runner, output},
    config::{Pane, Window},
};
use anyhow::{Context, Result};
use std::{collections::HashMap, env, os::unix::process::CommandExt, path::Path, process::Command};

pub struct Tmux;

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
        if inside() {
            runner.run(Command::new("tmux").args(["switch-client", "-t", &target(name)]))?;
            Ok(())
        } else {
            attach(name)
        }
    }

    fn kill(&self, runner: &Runner, name: &str) -> Result<()> {
        runner.run(Command::new("tmux").args(["kill-session", "-t", &target(name)]))?;
        Ok(())
    }

    /// Asks tmux once, since the TUI does this on every refresh. Without a tmux server,
    /// `list-panes` fails and prints nothing, so there are no sessions.
    fn list(&self, agents: AgentPositions) -> Result<Vec<RawSession>> {
        let format =
            "#{session_id}\t#{session_name}\t#{session_last_attached}\t#{window_id}\t#{pane_title}";
        let output = output(Command::new("tmux").args(["list-panes", "-a", "-F", format]))?;
        let output = String::from_utf8_lossy(&output.stdout);
        let current = current_id();
        let mut sessions = HashMap::<&str, RawSession>::new();
        // Panes come in order, so counting them gives each one's window and place in it
        let mut previous = None;
        let mut position = PanePosition { window: 0, pane: 0 };
        for line in output.lines() {
            let mut fields = line.splitn(5, '\t');
            let (Some(id), Some(name), Some(last_attached), Some(window), Some(title)) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                continue;
            };
            position = match previous {
                Some((session, last_window)) if session == id && last_window == window => {
                    PanePosition {
                        pane: position.pane + 1,
                        ..position
                    }
                }
                Some((session, _)) if session == id => PanePosition {
                    window: position.window + 1,
                    pane: 0,
                },
                _ => PanePosition { window: 0, pane: 0 },
            };
            previous = Some((id, window));
            let session = sessions.entry(name).or_insert_with(|| RawSession {
                name: name.to_owned(),
                current: false,
                repo_title: None,
                dir_title: None,
                last_attached: last_attached.parse().unwrap_or(0),
            });
            session.current |= current.as_deref() == Some(id);
            if agents.repo == Some(position) {
                session.repo_title = Some(title.to_owned());
            }
            if agents.dir == Some(position) {
                session.dir_title = Some(title.to_owned());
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
