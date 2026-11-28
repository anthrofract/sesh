use anyhow::{Context, Result, bail};
use serde::Deserialize;
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Directories containing projects, as absolute paths.
    pub roots: Vec<PathBuf>,
}

impl Config {
    /// Loads the config file, or the defaults when it doesn't exist.
    pub fn load() -> Result<Self> {
        let home = env::home_dir().context("could not determine the home directory")?;
        let path = config_dir(&home).join("sesh").join("config.toml");
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(err) => {
                return Err(err).with_context(|| format!("failed to read {}", path.display()));
            }
        };
        Self::parse(&text, &home).with_context(|| format!("invalid config {}", path.display()))
    }

    fn parse(text: &str, home: &Path) -> Result<Self> {
        let mut config: Self = toml::from_str(text)?;
        config.roots = config
            .roots
            .iter()
            .map(|root| expand_root(root, home))
            .collect::<Result<_>>()?;
        Ok(config)
    }
}

/// `$XDG_CONFIG_HOME`, falling back to `~/.config` when it's unset or not absolute.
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
}
