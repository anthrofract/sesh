use crate::jj;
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
                .filter(|path| jj::is_workspace(&path.join(DEFAULT_WORKSPACE)));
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

    pub fn get_mut(&mut self, name: &str) -> Result<&mut Project> {
        self.0
            .iter_mut()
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

    /// Creates a jj workspace at trunk.
    pub fn add_workspace(&mut self, name: &str) -> Result<()> {
        if self.workspaces.iter().any(|workspace| workspace == name) {
            bail!("project {} already has a workspace {name}", self.name);
        }
        jj::add_workspace(
            &self.default_workspace_path(),
            name,
            &self.path().join(name),
        )?;
        self.workspaces.push(name.to_owned());
        sort_workspaces(&mut self.workspaces);
        Ok(())
    }

    /// Forgets the jj workspace and deletes its directory. The default workspace can't be removed.
    pub fn remove_workspace(&mut self, name: &str) -> Result<()> {
        if name == DEFAULT_WORKSPACE {
            bail!("the default workspace can't be removed");
        }
        let dir = self.workspace_path(name)?;
        jj::forget_workspace(&self.default_workspace_path(), name)?;
        fs::remove_dir_all(&dir).with_context(|| format!("failed to delete {}", dir.display()))?;
        self.workspaces.retain(|workspace| workspace != name);
        Ok(())
    }

    fn default_workspace_path(&self) -> PathBuf {
        self.path().join(DEFAULT_WORKSPACE)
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
        if jj::is_workspace(&path) {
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

    #[test]
    fn adds_and_removes_workspaces() {
        let root = TempDir::new().unwrap();
        let default = root.path().join("demo").join(DEFAULT_WORKSPACE);
        fs::create_dir_all(&default).unwrap();
        let jj_workspaces = || {
            let output = std::process::Command::new("jj")
                .arg("-R")
                .arg(&default)
                .args(["workspace", "list", "-T", r#"name ++ "\n""#])
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
            String::from_utf8(output.stdout).unwrap()
        };
        let init = std::process::Command::new("jj")
            .args(["git", "init", "--colocate"])
            .arg(&default)
            .output()
            .unwrap();
        assert!(init.status.success(), "{init:?}");
        let mut projects = Projects::discover(&[root.path().to_path_buf()]).unwrap();
        let project = projects.get_mut("demo").unwrap();
        let dir = project.path().join("brave-otter");

        project.add_workspace("brave-otter").unwrap();

        assert_eq!(
            project.workspaces().collect::<Vec<_>>(),
            ["default", "brave-otter"]
        );
        assert!(jj::is_workspace(&dir));
        assert!(dir.join(".git").is_file(), "not colocated");
        assert_eq!(jj_workspaces(), "brave-otter\ndefault\n");

        project.remove_workspace("brave-otter").unwrap();

        assert_eq!(project.workspaces().collect::<Vec<_>>(), ["default"]);
        assert!(!dir.exists());
        assert_eq!(jj_workspaces(), "default\n");
        assert!(project.remove_workspace(DEFAULT_WORKSPACE).is_err());
    }
}
