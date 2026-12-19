use crate::{command::Runner, error::UserError, jj};
use anyhow::{Context, Result, bail};
use rand::seq::IndexedRandom;
use std::{
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

pub const DEFAULT_WORKSPACE: &str = "default";

#[derive(Debug, Default)]
pub struct Projects {
    repo_roots: Vec<PathBuf>,
    projects: Vec<Project>,
}

/// A jj repo at `<repo_root>/<name>` with one workspace per subdirectory, or a plain directory.
#[derive(Debug)]
pub struct Project {
    path: PathBuf,
    name: String,
    kind: ProjectKind,
    workspaces: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProjectKind {
    Repo,
    Dir,
}

impl Projects {
    pub fn discover(repo_roots: &[PathBuf], non_repo_dirs: &[PathBuf]) -> Result<Self> {
        let repo_roots = repo_roots
            .iter()
            .map(|root| resolve_dir(root))
            .collect::<Result<Vec<_>>>()?;
        let mut projects: Vec<Project> = Vec::new();
        for repo_root in &repo_roots {
            let paths = entries(repo_root)?
                .into_iter()
                .filter(|path| jj::is_workspace(&path.join(DEFAULT_WORKSPACE)));
            for path in paths {
                let name = dir_name(&path)?;
                check_unique_name(&projects, &name, &path)?;
                let workspaces = discover_workspaces(&path)?;
                projects.push(Project {
                    path,
                    name,
                    kind: ProjectKind::Repo,
                    workspaces,
                });
            }
        }
        for dir in non_repo_dirs {
            let path = resolve_dir(dir)?;
            let name = dir_name(&path)?;
            check_unique_name(&projects, &name, &path)?;
            projects.push(Project {
                path,
                name,
                kind: ProjectKind::Dir,
                workspaces: vec![DEFAULT_WORKSPACE.to_owned()],
            });
        }
        Ok(Self {
            repo_roots,
            projects,
        })
    }

    /// `repo_root` is a configured repo root's directory name.
    pub fn clone_project(
        &mut self,
        runner: &Runner,
        repo_root: &str,
        url: &str,
        name: Option<&str>,
    ) -> Result<&Project> {
        let repo_root = self
            .repo_roots
            .iter()
            .find(|path| path.file_name() == Some(repo_root.as_ref()))
            .ok_or_else(|| UserError(format!("No repo root named '{repo_root}'.")))?
            .clone();
        let name = name.unwrap_or_else(|| repo_name(url)).to_owned();
        if Path::new(&name).file_name() != Some(name.as_ref()) {
            bail!(UserError(format!(
                "Invalid project name '{name}': it must be a single directory name."
            )));
        }
        if let Ok(other) = self.get(&name) {
            bail!(UserError(format!(
                "Project '{name}' already exists in '{}'.",
                other.path().display()
            )));
        }
        let path = repo_root.join(&name);
        jj::clone(runner, url, &path.join(DEFAULT_WORKSPACE))
            .map_err(|err| UserError(format!("Failed to clone '{url}'.\n{err}")))?;
        self.projects.push(Project {
            path,
            name,
            kind: ProjectKind::Repo,
            workspaces: vec![DEFAULT_WORKSPACE.to_owned()],
        });
        Ok(self.projects.last().expect("the project was just added"))
    }

    pub fn get(&self, name: &str) -> Result<&Project> {
        self.projects
            .iter()
            .find(|project| project.name == name)
            .with_context(|| format!("no project named {name}"))
    }

    pub fn get_mut(&mut self, name: &str) -> Result<&mut Project> {
        self.projects
            .iter_mut()
            .find(|project| project.name == name)
            .with_context(|| format!("no project named {name}"))
    }

    /// Deletes the project's whole directory, not just its workspaces.
    pub fn delete_project(&mut self, name: &str) -> Result<Project> {
        let index = self
            .projects
            .iter()
            .position(|project| project.name == name)
            .with_context(|| format!("no project named {name}"))?;
        self.projects[index].ensure_repo()?;
        let path = self.projects[index].path();
        fs::remove_dir_all(path).with_context(|| format!("failed to delete {}", path.display()))?;
        Ok(self.projects.remove(index))
    }

    pub fn list(&self) -> &[Project] {
        &self.projects
    }

    pub fn repo_roots(&self) -> &[PathBuf] {
        &self.repo_roots
    }
}

impl Project {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_repo(&self) -> bool {
        self.kind == ProjectKind::Repo
    }

    pub fn ensure_repo(&self) -> Result<()> {
        if !self.is_repo() {
            bail!(self.not_a_repo_error());
        }
        Ok(())
    }

    pub fn repo_root(&self) -> Option<&Path> {
        self.is_repo().then(|| self.path.parent()).flatten()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn workspaces(&self) -> &[String] {
        &self.workspaces
    }

    /// `default` first, then by name, without changing the stored order
    pub fn sorted_workspaces(&self) -> Vec<&str> {
        let mut workspaces: Vec<&str> = self.workspaces.iter().map(String::as_str).collect();
        workspaces.sort_by_key(|workspace| (*workspace != DEFAULT_WORKSPACE, *workspace));
        workspaces
    }

    /// `<project>/<workspace>` for repos, or `<name>` for non-repo dirs.
    pub fn workspace_id(&self, workspace: &str) -> String {
        match self.kind {
            ProjectKind::Repo => format!("{}/{workspace}", self.name),
            ProjectKind::Dir => self.name.clone(),
        }
    }

    pub fn workspace_path(&self, name: &str) -> Result<PathBuf> {
        match self.kind {
            ProjectKind::Repo => {
                if !self.has_workspace(name) {
                    bail!("project {} has no workspace {name}", self.name);
                }
                Ok(self.path.join(name))
            }
            ProjectKind::Dir => {
                if name != DEFAULT_WORKSPACE {
                    bail!(self.not_a_repo_error());
                }
                Ok(self.path.clone())
            }
        }
    }

    pub fn last_operation(&self) -> Option<SystemTime> {
        self.is_repo()
            .then(|| jj::last_operation(&self.default_workspace_path()))
            .flatten()
    }

    /// Two random BIP39 words, such as `brave-oven`.
    pub fn unused_workspace_name(&self) -> String {
        let words = bip39::Language::English.word_list();
        let mut rng = rand::rng();
        let mut word = || words.choose(&mut rng).expect("the word list isn't empty");
        loop {
            let name = format!("{}-{}", word(), word());
            if !self.has_workspace(&name) {
                break name;
            }
        }
    }

    pub fn new_workspace(
        &mut self,
        runner: &Runner,
        name: &str,
        revision: Option<&str>,
    ) -> Result<()> {
        self.ensure_repo()?;
        if Path::new(name).file_name() != Some(name.as_ref()) {
            bail!(UserError(format!(
                "Invalid workspace name '{name}': it must be a single directory name."
            )));
        }
        if self.has_workspace(name) {
            bail!(UserError(format!(
                "Project '{}' already has a workspace '{name}'.",
                self.name
            )));
        }
        jj::add_workspace(
            runner,
            &self.default_workspace_path(),
            name,
            &self.path.join(name),
            revision,
        )?;
        self.workspaces.push(name.to_owned());
        Ok(())
    }

    pub fn revision_targets(&self) -> Result<Vec<String>> {
        self.ensure_repo()?;
        jj::revision_targets(&self.default_workspace_path())
    }

    pub fn fetch(&self, runner: &Runner) -> Result<()> {
        self.ensure_repo()?;
        jj::fetch(runner, &self.default_workspace_path())
    }

    pub fn delete_workspace(&mut self, runner: &Runner, name: &str) -> Result<()> {
        self.ensure_repo()?;
        if name == DEFAULT_WORKSPACE {
            bail!(UserError(
                "The default workspace can't be deleted.".to_owned()
            ));
        }
        let dir = self.workspace_path(name)?;
        jj::forget_workspace(runner, &self.default_workspace_path(), name)?;
        fs::remove_dir_all(&dir).with_context(|| format!("failed to delete {}", dir.display()))?;
        self.workspaces.retain(|workspace| workspace != name);
        Ok(())
    }

    fn has_workspace(&self, name: &str) -> bool {
        self.workspaces.iter().any(|workspace| workspace == name)
    }

    fn default_workspace_path(&self) -> PathBuf {
        self.path.join(DEFAULT_WORKSPACE)
    }

    fn not_a_repo_error(&self) -> UserError {
        UserError(format!("'{}' is not a jj repo.", self.name))
    }
}

fn resolve_dir(path: &Path) -> Result<PathBuf> {
    let canonical = path
        .canonicalize()
        .with_context(|| format!("failed to read {}", path.display()))?;
    if !canonical.is_dir() {
        bail!("{} is not a directory", path.display());
    }
    Ok(canonical)
}

fn check_unique_name(projects: &[Project], name: &str, path: &Path) -> Result<()> {
    if let Some(other) = projects.iter().find(|project| project.name == name) {
        bail!(
            "project {name} exists in both {} and {}",
            other.path().display(),
            path.display()
        );
    }
    Ok(())
}

fn discover_workspaces(dir: &Path) -> Result<Vec<String>> {
    let mut workspaces = Vec::new();
    for path in entries(dir)? {
        if jj::is_workspace(&path) {
            workspaces.push(dir_name(&path)?);
        }
    }
    Ok(workspaces)
}

/// `hashi` for `git@github.com:org/hashi.git`.
pub fn repo_name(url: &str) -> &str {
    let name = Path::new(url)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(url);
    name.strip_suffix(".git").unwrap_or(name)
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

        let projects = Projects::discover(&[root.path().to_path_buf()], &[]).unwrap();

        let mut found: Vec<(&str, Vec<&str>)> = projects
            .list()
            .iter()
            .map(|project| (project.name(), project.sorted_workspaces()))
            .collect();
        found.sort();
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

        assert!(
            Projects::discover(&[a.path().to_path_buf(), b.path().to_path_buf()], &[]).is_err()
        );
    }

    #[test]
    fn creates_and_deletes_workspaces() {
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
        let mut projects = Projects::discover(&[root.path().to_path_buf()], &[]).unwrap();
        let project = projects.get_mut("demo").unwrap();
        let dir = project.path().join("brave-otter");

        let runner = Runner::default();
        project.new_workspace(&runner, "brave-otter", None).unwrap();

        assert_eq!(project.workspaces(), ["default", "brave-otter"]);
        assert!(jj::is_workspace(&dir));
        assert!(dir.join(".git").is_file(), "not colocated");
        assert_eq!(jj_workspaces(), "brave-otter\ndefault\n");

        project.delete_workspace(&runner, "brave-otter").unwrap();

        assert_eq!(project.workspaces(), ["default"]);
        assert!(!dir.exists());
        assert_eq!(jj_workspaces(), "default\n");
        assert!(
            project
                .delete_workspace(&runner, DEFAULT_WORKSPACE)
                .is_err()
        );
    }

    #[test]
    fn creates_workspace_on_target_revision() {
        let root = TempDir::new().unwrap();
        let default = root.path().join("demo").join(DEFAULT_WORKSPACE);
        fs::create_dir_all(&default).unwrap();
        let run_jj = |repo: &Path, args: &[&str]| {
            let output = std::process::Command::new("jj")
                .arg("-R")
                .arg(repo)
                .args(args)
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
        run_jj(&default, &["describe", "-m", "target commit"]);
        run_jj(
            &default,
            &["bookmark", "create", "feature/topic", "-r", "@"],
        );
        run_jj(&default, &["new"]);

        let target_change = run_jj(
            &default,
            &[
                "log",
                "--no-graph",
                "-r",
                "feature/topic",
                "-T",
                "change_id.shortest(8)",
            ],
        );
        let target_commit = run_jj(
            &default,
            &[
                "log",
                "--no-graph",
                "-r",
                "feature/topic",
                "-T",
                "commit_id.shortest(8)",
            ],
        );

        let mut projects = Projects::discover(&[root.path().to_path_buf()], &[]).unwrap();
        let project = projects.get_mut("demo").unwrap();
        let targets = project.revision_targets().unwrap();

        assert!(targets.contains(&"feature/topic".to_owned()), "{targets:?}");
        assert!(targets.contains(&target_change), "{targets:?}");
        assert!(targets.contains(&target_commit), "{targets:?}");

        project
            .new_workspace(&Runner::default(), "from-target", Some("feature/topic"))
            .unwrap();

        let parent_commit = run_jj(
            &project.path().join("from-target"),
            &[
                "log",
                "--no-graph",
                "-r",
                "@-",
                "-T",
                "commit_id.shortest(8)",
            ],
        );
        assert_eq!(parent_commit, target_commit);
    }

    #[test]
    fn clones_projects() {
        let (source, root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let repo = source.path().join("hashi.git");
        let init = std::process::Command::new("jj")
            .args(["git", "init", "--colocate"])
            .arg(&repo)
            .output()
            .unwrap();
        assert!(init.status.success(), "{init:?}");
        let url = repo.to_str().unwrap();
        let root_name = root.path().file_name().unwrap().to_str().unwrap();
        let mut projects = Projects::discover(&[root.path().to_path_buf()], &[]).unwrap();

        let runner = Runner::default();
        let project = projects
            .clone_project(&runner, root_name, url, None)
            .unwrap();

        assert_eq!(project.name(), "hashi");
        let default = project.default_workspace_path();
        assert!(jj::is_workspace(&default));
        assert!(default.join(".git").is_dir(), "not colocated");
        let rediscovered = Projects::discover(&[root.path().to_path_buf()], &[]).unwrap();
        assert_eq!(rediscovered.get("hashi").unwrap().path(), project.path());
        assert!(
            projects
                .clone_project(&runner, root_name, url, None)
                .is_err()
        );
        assert!(
            projects
                .clone_project(&runner, root_name, url, Some("../x"))
                .is_err()
        );
        assert!(
            projects
                .clone_project(&runner, "nope", url, Some("x"))
                .is_err()
        );
    }

    #[test]
    fn fetches_projects() {
        let (source, root) = (TempDir::new().unwrap(), TempDir::new().unwrap());
        let repo = source.path().join("hashi.git");
        let run_jj = |dir: &Path, args: &[&str]| {
            let output = std::process::Command::new("jj")
                .arg("-R")
                .arg(dir)
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "{output:?}");
        };
        let init = std::process::Command::new("jj")
            .args(["git", "init", "--colocate"])
            .arg(&repo)
            .output()
            .unwrap();
        assert!(init.status.success(), "{init:?}");
        let root_name = root.path().file_name().unwrap().to_str().unwrap();
        let mut projects = Projects::discover(&[root.path().to_path_buf()], &[]).unwrap();
        let runner = Runner::default();
        projects
            .clone_project(&runner, root_name, repo.to_str().unwrap(), None)
            .unwrap();

        run_jj(&repo, &["describe", "-m", "upstream commit"]);
        run_jj(&repo, &["bookmark", "create", "fetched-branch", "-r", "@"]);

        let project = projects.get("hashi").unwrap();
        assert!(
            !project
                .revision_targets()
                .unwrap()
                .contains(&"fetched-branch@origin".to_owned())
        );

        project.fetch(&runner).unwrap();

        assert!(
            project
                .revision_targets()
                .unwrap()
                .contains(&"fetched-branch@origin".to_owned())
        );
    }

    #[test]
    fn discovers_non_repo_dirs() {
        let root = TempDir::new().unwrap();
        let scratch = root.path().join("scratch");
        fs::create_dir_all(&scratch).unwrap();
        let mut projects = Projects::discover(&[], std::slice::from_ref(&scratch)).unwrap();
        let project = projects.get("scratch").unwrap();
        assert!(!project.is_repo());
        assert_eq!(project.repo_root(), None);
        assert_eq!(project.path(), scratch.canonicalize().unwrap());
        assert_eq!(project.workspaces(), [DEFAULT_WORKSPACE]);
        assert_eq!(project.workspace_id(DEFAULT_WORKSPACE), "scratch");
        assert_eq!(
            project.workspace_path(DEFAULT_WORKSPACE).unwrap(),
            scratch.canonicalize().unwrap()
        );
        assert!(project.workspace_path("other").is_err());
        assert!(projects.delete_project("scratch").is_err());
        assert!(scratch.exists());
    }
}
