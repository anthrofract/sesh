use anyhow::{Context, Result, bail};
use serde::{Deserialize, Deserializer};
use std::{
    env, fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Absolute, with `~` expanded.
    pub repo_roots: Vec<PathBuf>,
    /// Absolute, with `~` expanded.
    pub non_repo_dirs: Vec<PathBuf>,
    /// The layout of new repo sessions.
    pub repo_windows: Vec<Window>,
    /// The layout of new non-repo dir sessions. Defaults to `repo_windows`.
    dir_windows: Option<Vec<Window>>,
    /// The shell to start in each Tern or rex pane.
    pub shell: Option<String>,
    /// How often the TUI refreshes automatically, parsed from `refresh_ms`. `0` disables it.
    #[serde(rename = "refresh_ms", deserialize_with = "deserialize_refresh_ms")]
    pub refresh_interval: Option<Duration>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            repo_roots: Vec::new(),
            non_repo_dirs: Vec::new(),
            repo_windows: vec![Window {
                panes: vec![Pane::Shell { command: None }],
            }],
            dir_windows: None,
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

/// Without a command, a shell pane is a plain shell.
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
    pub command: String,
    /// Replaces `command` when starting with a prompt, which is in `$SESH_PROMPT`.
    pub prompt_command: String,
}
impl Config {
    pub fn load() -> Result<Self> {
        let home = env::home_dir().context("could not determine the home directory")?;
        let path = config_dir(&home).join("sesh").join("config.toml");
        match fs::read_to_string(&path) {
            Ok(text) => Self::parse(&text, &home)
                .with_context(|| format!("invalid config {}", path.display())),
            Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(err).with_context(|| format!("failed to read {}", path.display())),
        }
    }

    pub fn dir_windows(&self) -> &[Window] {
        self.dir_windows.as_deref().unwrap_or(&self.repo_windows)
    }

    fn parse(text: &str, home: &Path) -> Result<Self> {
        let mut config: Self = toml::from_str(text)?;
        config.repo_roots = config
            .repo_roots
            .iter()
            .map(|path| expand_path("repo_root", path, home))
            .collect::<Result<_>>()?;
        config.non_repo_dirs = config
            .non_repo_dirs
            .iter()
            .map(|path| expand_path("non_repo_dir", path, home))
            .collect::<Result<_>>()?;
        validate_windows("repo_windows", &config.repo_windows)?;
        if let Some(windows) = &config.dir_windows {
            validate_windows("dir_windows", windows)?;
        }
        Ok(config)
    }
}

fn validate_windows(name: &str, windows: &[Window]) -> Result<()> {
    if windows.is_empty() {
        bail!("{name} must not be empty");
    }
    if windows.iter().any(|window| window.panes.is_empty()) {
        bail!("every window in {name} needs at least one pane");
    }
    let mut has_agent = false;
    for pane in windows.iter().flat_map(|window| &window.panes) {
        let Pane::Agent { agent } = pane else {
            continue;
        };
        if has_agent {
            bail!("at most one pane in {name} can be the agent");
        }
        if agent.process.trim().is_empty() {
            bail!("agent process in {name} must not be empty");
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

    #[test]
    fn expands_tilde_in_paths() {
        let config = Config::parse(
            r#"
            repo_roots = ["~/work", "/srv/repos"]
            non_repo_dirs = ["~/scratch", "/tmp/notes"]
            "#,
            Path::new("/home/me"),
        )
        .unwrap();
        assert_eq!(
            config.repo_roots,
            [PathBuf::from("/home/me/work"), PathBuf::from("/srv/repos")]
        );
        assert_eq!(
            config.non_repo_dirs,
            [
                PathBuf::from("/home/me/scratch"),
                PathBuf::from("/tmp/notes")
            ]
        );
    }

    #[test]
    fn rejects_relative_paths() {
        assert!(Config::parse(r#"repo_roots = ["work"]"#, Path::new("/home/me")).is_err());
        assert!(Config::parse(r#"repo_roots = ["~work"]"#, Path::new("/home/me")).is_err());
        assert!(Config::parse(r#"non_repo_dirs = ["scratch"]"#, Path::new("/home/me")).is_err());
        assert!(Config::parse(r#"non_repo_dirs = ["~scratch"]"#, Path::new("/home/me")).is_err());
    }

    #[test]
    fn rejects_invalid_layouts() {
        let agent = r#"{ agent = { process = "omp", command = "omp", prompt_command = "omp" } }"#;
        let invalid = [
            "repo_windows = []".to_owned(),
            "dir_windows = []".to_owned(),
            "repo_windows = [{ panes = [] }]".to_owned(),
            "dir_windows = [{ panes = [] }]".to_owned(),
            format!("repo_windows = [{{ panes = [{agent}, {agent}] }}]"),
            format!("dir_windows = [{{ panes = [{agent}, {agent}] }}]"),
            r#"repo_windows = [{ panes = [{ agent = { process = " ", command = "omp", prompt_command = "omp" } }] }]"#.to_owned(),
            r#"repo_windows = [{ panes = [{ agent = { process = "omp", prompt_command = "omp" } }] }]"#.to_owned(),
            r#"repo_windows = [{ panes = [{ command = "nvim", agent = { process = "omp", command = "omp", prompt_command = "omp" } }] }]"#.to_owned(),
            r#"repo_windows = [{ panes = [{ comand = "nvim" }] }]"#.to_owned(),
        ];
        for text in invalid {
            assert!(
                Config::parse(&text, Path::new("/home/me")).is_err(),
                "{text}"
            );
        }
    }
}
