use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer};
use std::{
    env, fs,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub tasks_dir: PathBuf,
    pub repo_roots: Vec<PathBuf>,
    pub windows: Vec<Window>,
    repo_windows: Option<Vec<Window>>,
    /// The shell to start in each Tern or rex pane.
    pub shell: Option<String>,
    /// How often the TUI refreshes automatically, parsed from `refresh_ms`. `0` disables it.
    #[serde(rename = "refresh_ms", deserialize_with = "deserialize_refresh_ms")]
    pub refresh_interval: Option<Duration>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            tasks_dir: PathBuf::from("~/tasks"),
            repo_roots: Vec::new(),
            windows: vec![Window {
                panes: vec![Pane::Shell { command: None }],
            }],
            repo_windows: None,
            shell: None,
            refresh_interval: Some(Duration::from_millis(2250)),
        }
    }
}

/// Its panes are columns, left to right.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub panes: Vec<Pane>,
}

/// Without a command or prompt, either pane starts a plain shell.
#[derive(Debug, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum Pane {
    Shell { command: Option<String> },
    Agent { agent: AgentPane },
}

impl Pane {
    pub fn is_agent(&self) -> bool {
        matches!(self, Self::Agent { .. })
    }
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentPane {
    /// Foreground process name identifying the agent, even in a different pane
    pub process: String,
    pub command: Option<String>,
    /// Runs when starting with a prompt, which is in `$SESH_PROMPT`.
    pub prompt_command: String,
}

impl Config {
    pub fn load() -> Result<Self> {
        let home = env::home_dir().context("could not determine the home directory")?;
        let path = config_dir(&home).join("sesh").join("config.toml");
        let text = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        Self::parse(&text, &home).with_context(|| format!("invalid config {}", path.display()))
    }

    fn parse(text: &str, home: &Path) -> Result<Self> {
        let mut config: Self = toml::from_str(text)?;
        if config.repo_roots.is_empty() {
            bail!("repo_roots must contain at least one path");
        }
        config.tasks_dir = expand_path("tasks_dir", &config.tasks_dir, home)?;
        for root in &mut config.repo_roots {
            *root = expand_path("repo_root", root, home)?;
        }
        validate_windows("windows", &config.windows)?;
        if let Some(windows) = &config.repo_windows {
            validate_windows("repo_windows", windows)?;
        }
        Ok(config)
    }

    pub fn repo_windows(&self) -> &[Window] {
        self.repo_windows.as_deref().unwrap_or(&self.windows)
    }
}

fn validate_windows(key: &str, windows: &[Window]) -> Result<()> {
    if windows.is_empty() {
        bail!("{key} must not be empty");
    }
    if windows.iter().any(|window| window.panes.is_empty()) {
        bail!("every window in {key} needs at least one pane");
    }
    let mut has_agent = false;
    for pane in windows.iter().flat_map(|window| &window.panes) {
        let Pane::Agent { agent } = pane else {
            continue;
        };
        if has_agent {
            bail!("at most one pane in {key} can be the agent");
        }
        if agent.process.trim().is_empty() {
            bail!("agent process in {key} must not be empty");
        }
        has_agent = true;
    }
    Ok(())
}

/// `$XDG_CONFIG_HOME`, or `~/.config` when it's unset or relative.
fn config_dir(home: &Path) -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
}

fn expand_path(kind: &str, path: &Path, home: &Path) -> Result<PathBuf> {
    let expanded = match path.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => path.to_path_buf(),
    };
    if !expanded.is_absolute() {
        bail!(
            "{kind} {} must be an absolute path or start with ~",
            path.display()
        );
    }
    Ok(expanded)
}

fn deserialize_refresh_ms<'de, D>(deserializer: D) -> Result<Option<Duration>, D::Error>
where
    D: Deserializer<'de>,
{
    let ms = u64::deserialize(deserializer)?;
    Ok((ms > 0).then(|| Duration::from_millis(ms)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_with_root(text: &str) -> Result<Config> {
        Config::parse(
            &format!("repo_roots = [\"~/work\"]\n{text}"),
            Path::new("/home/me"),
        )
    }

    #[test]
    fn requires_at_least_one_repo_root() {
        for text in ["", "repo_roots = []"] {
            let err = Config::parse(text, Path::new("/home/me")).unwrap_err();
            assert!(err.to_string().contains("repo_roots"), "{err}");
        }
    }

    #[test]
    fn expands_default_tasks_dir() {
        let config = parse_with_root("").unwrap();
        assert_eq!(config.tasks_dir, Path::new("/home/me/tasks"));
    }

    #[test]
    fn expands_tilde_in_paths() {
        let config = Config::parse(
            r#"
            tasks_dir = "~/scratch"
            repo_roots = ["~/work", "/srv/repos"]
            "#,
            Path::new("/home/me"),
        )
        .unwrap();
        assert_eq!(
            config.repo_roots,
            [PathBuf::from("/home/me/work"), PathBuf::from("/srv/repos")]
        );
        assert_eq!(config.tasks_dir, Path::new("/home/me/scratch"));
    }

    #[test]
    fn rejects_relative_paths() {
        assert!(Config::parse(r#"repo_roots = ["work"]"#, Path::new("/home/me")).is_err());
        assert!(Config::parse(r#"repo_roots = ["~work"]"#, Path::new("/home/me")).is_err());
        assert!(parse_with_root(r#"tasks_dir = "scratch""#).is_err());
        assert!(parse_with_root(r#"tasks_dir = "~scratch""#).is_err());
    }

    #[test]
    fn repo_sessions_use_task_windows_by_default() {
        let config = parse_with_root(
            r#"
            windows = [
                { panes = [{ command = "nvim" }, {}] },
                { panes = [{ agent = { process = "omp", command = "omp", prompt_command = "omp" } }] }
            ]
            "#,
        )
        .unwrap();
        assert!(matches!(
            config.windows[0].panes.as_slice(),
            [Pane::Shell { command: Some(cmd) }, Pane::Shell { command: None }] if cmd == "nvim"
        ));
        assert!(config.repo_windows()[1].panes[0].is_agent());
    }

    #[test]
    fn repo_agent_can_start_as_a_shell() {
        let config = parse_with_root(
            r#"
            [[windows]]
            panes = [{ agent = { process = "omp", command = "omp --continue", prompt_command = "omp" } }]
            [[repo_windows]]
            panes = [{ agent = { process = "omp", prompt_command = "omp $SESH_PROMPT" } }]
            "#,
        )
        .unwrap();
        let task = &config.windows[0].panes[0];
        let repo = &config.repo_windows()[0].panes[0];
        let (Pane::Agent { agent: task }, Pane::Agent { agent: repo }) = (task, repo) else {
            panic!("expected both layouts to have an agent");
        };
        assert_eq!(task.command.as_deref(), Some("omp --continue"));
        assert_eq!(repo.command, None);
        assert_eq!(repo.process, "omp");
        assert_eq!(repo.prompt_command, "omp $SESH_PROMPT");
    }

    #[test]
    fn rejects_invalid_layouts() {
        let agent = r#"{ agent = { process = "omp", prompt_command = "omp" } }"#;
        for layout in [
            "[]",
            "[{ panes = [] }]",
            &format!("[{{ panes = [{agent}, {agent}] }}]"),
            &format!("[{{ panes = [{agent}] }}, {{ panes = [{agent}] }}]"),
            r#"[{ panes = [{ agent = { process = " ", prompt_command = "omp" } }] }]"#,
        ] {
            for key in ["windows", "repo_windows"] {
                let text = format!("{key} = {layout}");
                let err = parse_with_root(&text).unwrap_err();
                assert!(
                    err.to_string().split_whitespace().any(|word| word == key),
                    "{text}: {err}"
                );
            }
        }
    }

    #[test]
    fn rejects_invalid_panes() {
        for text in [
            r#"windows = [{ panes = [{ agent = { process = "omp", command = "omp" } }] }]"#,
            r#"windows = [{ panes = [{ command = "nvim", agent = { process = "omp", command = "omp", prompt_command = "omp" } }] }]"#,
            r#"windows = [{ panes = [{ comand = "nvim" }] }]"#,
        ] {
            assert!(parse_with_root(text).is_err(), "{text}");
        }
    }
}
