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
    pub roots: Vec<PathBuf>,
    /// The layout of new sessions.
    pub windows: Vec<Window>,
    /// The shell rex starts in each pane. Defaults to the login shell.
    pub shell: Option<String>,
    /// How often the TUI refreshes automatically, parsed from `refresh_ms`. `0` disables it.
    #[serde(rename = "refresh_ms", deserialize_with = "deserialize_refresh_ms")]
    pub refresh_interval: Option<Duration>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            windows: vec![Window {
                panes: vec![Pane::Shell { command: None }],
            }],
            shell: None,
            refresh_interval: Some(Duration::from_millis(2250)),
        }
    }
}

/// Its panes are equal-width columns, left to right.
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

    fn parse(text: &str, home: &Path) -> Result<Self> {
        let mut config: Self = toml::from_str(text)?;
        config.roots = config
            .roots
            .iter()
            .map(|root| expand_root(root, home))
            .collect::<Result<_>>()?;
        let panes = config.windows.iter().flat_map(|window| &window.panes);
        let agents = panes.filter(|pane| pane.is_agent());
        if config.windows.is_empty() {
            bail!("windows must not be empty");
        }
        if config.windows.iter().any(|window| window.panes.is_empty()) {
            bail!("every window needs at least one pane");
        }
        if agents.count() > 1 {
            bail!("at most one pane can be the agent");
        }
        Ok(config)
    }
}

/// `$XDG_CONFIG_HOME`, or `~/.config` when it's unset or relative.
fn config_dir(home: &Path) -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .unwrap_or_else(|| home.join(".config"))
}

fn expand_root(root: &Path, home: &Path) -> Result<PathBuf> {
    let expanded = match root.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => root.to_path_buf(),
    };
    if !expanded.is_absolute() {
        bail!(
            "root {} must be an absolute path or start with ~",
            root.display()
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
    fn expands_tilde_in_roots() {
        let config =
            Config::parse(r#"roots = ["~/work", "/srv/repos"]"#, Path::new("/home/me")).unwrap();
        assert_eq!(
            config.roots,
            [PathBuf::from("/home/me/work"), PathBuf::from("/srv/repos")]
        );
    }

    #[test]
    fn rejects_relative_roots() {
        assert!(Config::parse(r#"roots = ["work"]"#, Path::new("/home/me")).is_err());
        assert!(Config::parse(r#"roots = ["~work"]"#, Path::new("/home/me")).is_err());
    }

    #[test]
    fn parses_layouts() {
        let config = Config::parse(
            r#"
            [[windows]]
            panes = [{ command = "nvim" }]

            [[windows]]
            panes = [
              {},
              { agent = { command = "omp", prompt_command = "omp $env.SESH_PROMPT" } },
            ]
            "#,
            Path::new("/home/me"),
        )
        .unwrap();
        let [first, second] = &config.windows[..] else {
            panic!("expected 2 windows");
        };
        assert!(matches!(&first.panes[0], Pane::Shell { command: Some(c) } if c == "nvim"));
        assert!(matches!(second.panes[0], Pane::Shell { command: None }));
        let Pane::Agent { agent } = &second.panes[1] else {
            panic!("expected the agent pane");
        };
        assert_eq!(agent.command, "omp");
        assert_eq!(agent.prompt_command, "omp $env.SESH_PROMPT");
    }

    #[test]
    fn defaults_to_one_shell() {
        let config = Config::parse("", Path::new("/home/me")).unwrap();
        let [window] = &config.windows[..] else {
            panic!("expected 1 window");
        };
        let [pane] = &window.panes[..] else {
            panic!("expected 1 pane");
        };
        assert!(matches!(pane, Pane::Shell { command: None }));
    }

    #[test]
    fn rejects_invalid_layouts() {
        let agent = r#"{ agent = { command = "omp", prompt_command = "omp" } }"#;
        let invalid = [
            "windows = []".to_owned(),
            "windows = [{ panes = [] }]".to_owned(),
            format!("windows = [{{ panes = [{agent}, {agent}] }}]"),
            r#"windows = [{ panes = [{ agent = { prompt_command = "omp" } }] }]"#.to_owned(),
            r#"windows = [{ panes = [{ command = "nvim", agent = { command = "omp", prompt_command = "omp" } }] }]"#.to_owned(),
            r#"windows = [{ panes = [{ comand = "nvim" }] }]"#.to_owned(),
        ];
        for text in invalid {
            assert!(
                Config::parse(&text, Path::new("/home/me")).is_err(),
                "{text}"
            );
        }
    }

    #[test]
    fn parses_refresh_ms() {
        let home = Path::new("/home/me");
        let default = Config::parse("", home).unwrap();
        assert_eq!(default.refresh_interval, Some(Duration::from_millis(2250)));

        let custom = Config::parse("refresh_ms = 500", home).unwrap();
        assert_eq!(custom.refresh_interval, Some(Duration::from_millis(500)));

        let disabled = Config::parse("refresh_ms = 0", home).unwrap();
        assert_eq!(disabled.refresh_interval, None);
    }
}
