use anyhow::{Context, Result, bail};
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
};

/// Name of the workspace that holds the project's repo.
pub const DEFAULT_WORKSPACE: &str = "default";

/// All projects found in the configured roots, sorted by name. Names are unique.
#[derive(Debug)]
pub struct Projects(Vec<Project>);

/// A jj repo at `<root>/<name>`, whose workspaces are its subdirectories.
#[derive(Debug)]
pub struct Project {
    root: PathBuf,
    name: String,
    /// Sorted by name, with the default workspace first. Always contains the default workspace.
    workspaces: Vec<String>,
}

impl Projects {
    /// Finds the projects in `roots`: directories containing a `default` jj workspace. Roots
    /// that don't exist are skipped, and a project name found in more than one root is an error.
    pub fn discover(roots: &[PathBuf]) -> Result<Self> {
        let roots = roots
            .iter()
            .filter_map(|root| match root.canonicalize() {
                Ok(root) => Some(Ok(root)),
                Err(err) if err.kind() == io::ErrorKind::NotFound => None,
                Err(err) => {
                    Some(Err(err).with_context(|| format!("failed to read {}", root.display())))
                }
            })
            .collect::<Result<Vec<_>>>()?;
        let mut projects: Vec<Project> = Vec::new();
        for root in roots {
            let paths = entries(&root)?
                .into_iter()
                .filter(|path| path.join(DEFAULT_WORKSPACE).join(".jj").is_dir());
            for path in paths {
                let name = dir_name(&path)?;
                if let Some(other) = projects.iter().find(|project| project.name == name) {
                    bail!(
                        "project {name} exists in both {} and {}",
                        other.path().display(),
                        path.display()
                    );
                }
                let workspaces = discover_workspaces(&path)?;
                projects.push(Project {
                    root: root.clone(),
                    name,
                    workspaces,
                });
            }
        }
        projects.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(Self(projects))
    }

    pub fn iter(&self) -> impl Iterator<Item = &Project> {
        self.0.iter()
    }

    pub fn get(&self, name: &str) -> Result<&Project> {
        self.0
            .iter()
            .find(|project| project.name == name)
            .with_context(|| format!("no project named {name}"))
    }

    /// The project containing `dir`, which must be a canonical path.
    pub fn current(&self, dir: &Path) -> Option<&Project> {
        self.0
            .iter()
            .find(|project| project.relative(dir).is_some())
    }
}

impl Project {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn path(&self) -> PathBuf {
        self.root.join(&self.name)
    }

    pub fn workspaces(&self) -> impl Iterator<Item = &str> {
        self.workspaces.iter().map(String::as_str)
    }

    pub fn workspace_path(&self, name: &str) -> Result<PathBuf> {
        if !self.workspaces.iter().any(|workspace| workspace == name) {
            bail!("project {} has no workspace {name}", self.name);
        }
        Ok(self.path().join(name))
    }

    /// Creates a jj workspace at `trunk()`.
    pub fn add_workspace(&mut self, name: &str) -> Result<()> {
        if self.workspaces.iter().any(|workspace| workspace == name) {
            bail!("project {} already has a workspace {name}", self.name);
        }
        // TODO: Create the jj workspace in the project's directory, starting at `trunk()`.
        self.workspaces.push(name.to_owned());
        sort_workspaces(&mut self.workspaces);
        Ok(())
    }

    /// Forgets the jj workspace and deletes its directory. The default workspace can't be removed.
    pub fn remove_workspace(&mut self, name: &str) -> Result<()> {
        if name == DEFAULT_WORKSPACE {
            bail!("the default workspace can't be removed");
        }
        self.workspace_path(name)?;
        // TODO: Forget the jj workspace and delete its directory.
        self.workspaces.retain(|workspace| workspace != name);
        Ok(())
    }

    /// The workspace containing `dir`, which must be a canonical path.
    pub fn current_workspace(&self, dir: &Path) -> Option<&str> {
        let first = self.relative(dir)?.components().next()?;
        self.workspaces()
            .find(|workspace| first == Component::Normal(workspace.as_ref()))
    }

    /// `dir` relative to the project's directory, if it's inside it.
    fn relative<'a>(&self, dir: &'a Path) -> Option<&'a Path> {
        let mut rest = dir.strip_prefix(&self.root).ok()?.components();
        (rest.next()? == Component::Normal(self.name.as_ref())).then_some(rest.as_path())
    }
}

/// The workspace names in a project's directory, sorted with the default workspace first.
fn discover_workspaces(dir: &Path) -> Result<Vec<String>> {
    let mut workspaces = Vec::new();
    for path in entries(dir)? {
        if path.join(".jj").is_dir() {
            workspaces.push(dir_name(&path)?);
        }
    }
    sort_workspaces(&mut workspaces);
    Ok(workspaces)
}

/// Sorts workspace names by name, with the default workspace first.
fn sort_workspaces(workspaces: &mut [String]) {
    workspaces.sort_by(|a, b| {
        (a != DEFAULT_WORKSPACE)
            .cmp(&(b != DEFAULT_WORKSPACE))
            .then_with(|| a.cmp(b))
    });
}

fn entries(dir: &Path) -> Result<Vec<PathBuf>> {
    let context = || format!("failed to read {}", dir.display());
    fs::read_dir(dir)
        .with_context(context)?
        .map(|entry| entry.map(|entry| entry.path()).with_context(context))
        .collect()
}

fn dir_name(path: &Path) -> Result<String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .with_context(|| format!("{} is not a valid UTF-8 name", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    fn mkdirs(root: &Path, dirs: &[&[&str]]) {
        for components in dirs {
            let path = components
                .iter()
                .fold(root.to_path_buf(), |path, component| path.join(component));
            fs::create_dir_all(path).unwrap();
        }
    }

    #[test]
    fn discovers_projects_and_workspaces() {
        let root = TempDir::new().unwrap();
        mkdirs(
            root.path(),
            &[
                &["hashi", "default", ".jj"],
                &["hashi", "brave-otter", ".jj"],
                &["hashi", "notes"],
                &["sui", "default", ".jj"],
                &["no-default", "other", ".jj"],
                &["plain"],
            ],
        );

        let projects = Projects::discover(&[root.path().to_path_buf()]).unwrap();

        let found: Vec<(&str, Vec<&str>)> = projects
            .iter()
            .map(|project| (project.name(), project.workspaces().collect()))
            .collect();
        assert_eq!(
            found,
            [
                ("hashi", vec!["default", "brave-otter"]),
                ("sui", vec!["default"])
            ]
        );
    }

    #[test]
    fn rejects_duplicate_project_names() {
        let (a, b) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        mkdirs(a.path(), &[&["hashi", "default", ".jj"]]);
        mkdirs(b.path(), &[&["hashi", "default", ".jj"]]);

        assert!(Projects::discover(&[a.path().to_path_buf(), b.path().to_path_buf()]).is_err());
    }

    #[test]
    fn finds_current_project_and_workspace() {
        let root = TempDir::new().unwrap();
        mkdirs(
            root.path(),
            &[
                &["hashi", "default", ".jj"],
                &["hashi", "brave-otter", ".jj"],
                &["hashi", "brave-otter", "src"],
                &["hashi-2", "default", ".jj"],
            ],
        );
        let projects = Projects::discover(&[root.path().to_path_buf()]).unwrap();
        let hashi = projects.get("hashi").unwrap();
        let dir = hashi.path().join("brave-otter").join("src");

        assert_eq!(projects.current(&dir).unwrap().name(), "hashi");
        assert_eq!(hashi.current_workspace(&dir), Some("brave-otter"));
        assert_eq!(hashi.current_workspace(&hashi.path()), None);
        assert_eq!(
            projects
                .current(&projects.get("hashi-2").unwrap().path())
                .unwrap()
                .name(),
            "hashi-2"
        );
    }
}
