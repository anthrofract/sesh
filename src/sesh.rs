//! The tasks, repos and sessions that the CLI and TUI act on

use crate::{
    command::Runner,
    config::{Config, Pane},
    error::UserError,
    multiplexer::{Multiplexer, Sessions},
    repo::{Repo, Repos},
    task::{Task, Tasks},
};
use anyhow::{Result, bail};
use serde::Serialize;
use std::{
    env, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
pub struct TaskInfo {
    pub id: String,
    pub path: PathBuf,
    pub running: bool,
    pub repos: Vec<CheckoutInfo>,
}

impl TaskInfo {
    fn new(task: &Task, running: bool) -> Self {
        Self {
            id: task.id().to_owned(),
            path: task.path().to_path_buf(),
            running,
            repos: task
                .repos()
                .iter()
                .map(|name| CheckoutInfo {
                    name: name.clone(),
                    path: task.checkout_path(name),
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CheckoutInfo {
    pub name: String,
    pub path: PathBuf,
}

#[derive(Debug, Serialize)]
pub struct RepoInfo {
    pub name: String,
    pub repo_root: PathBuf,
    pub path: PathBuf,
}

impl RepoInfo {
    fn new(repo: &Repo) -> Self {
        Self {
            name: repo.name().to_owned(),
            repo_root: repo.repo_root().to_path_buf(),
            path: repo.path().to_path_buf(),
        }
    }
}

pub struct Sesh {
    multiplexer: Multiplexer,
    config: Config,
    repos: Repos,
    tasks: Tasks,
}

impl Sesh {
    pub fn new(multiplexer: Multiplexer, config: Config) -> Self {
        Self {
            multiplexer,
            config,
            repos: Repos::default(),
            tasks: Tasks::default(),
        }
    }

    pub fn repos(&self) -> &Repos {
        &self.repos
    }

    pub fn tasks(&self) -> &Tasks {
        &self.tasks
    }

    pub fn load(&mut self) -> Result<()> {
        let repos = Repos::discover(&self.config.repo_roots)?;
        check_disjoint(&self.config.tasks_dir, repos.repo_roots())?;
        let tasks = Tasks::discover(&self.config.tasks_dir)?;
        self.repos = repos;
        self.tasks = tasks;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<TaskInfo>> {
        let running = self.sessions()?.running;
        Ok(self
            .tasks
            .list()
            .iter()
            .map(|task| TaskInfo::new(task, running.contains_key(task.id())))
            .collect())
    }

    pub fn show(&self, task: Option<&str>) -> Result<TaskInfo> {
        let (id, running) = self.resolve_task(task)?;
        let running = self.is_running(&id, running)?;
        Ok(TaskInfo::new(self.tasks.get(&id)?, running))
    }

    pub fn list_repos(&self) -> Vec<RepoInfo> {
        let mut repos: Vec<_> = self.repos.list().iter().map(RepoInfo::new).collect();
        repos.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        repos
    }

    pub fn sessions(&self) -> Result<Sessions> {
        self.multiplexer.sessions(&self.tasks, &self.config.windows)
    }

    fn resolve_task(&self, explicit: Option<&str>) -> Result<(String, Option<bool>)> {
        if let Some(id) = explicit {
            self.tasks.get(id)?;
            return Ok((id.to_owned(), None));
        }
        if let Some(id) = env::current_dir()
            .ok()
            .and_then(|cwd| self.tasks.task_for_dir(&cwd).map(str::to_owned))
        {
            return Ok((id, None));
        }
        if let Some(id) = self
            .sessions()
            .ok()
            .and_then(|s| self.tasks.get(&s.current).ok().map(|t| t.id().to_owned()))
        {
            return Ok((id, Some(true)));
        }
        bail!(UserError(
            "No task specified and not inside a task.".to_owned()
        ));
    }

    fn is_running(&self, id: &str, running: Option<bool>) -> Result<bool> {
        match running {
            Some(running) => Ok(running),
            None => Ok(self.sessions()?.running.contains_key(id)),
        }
    }

    pub fn new_task(
        &mut self,
        runner: &Runner,
        name: Option<&str>,
        repos: &[String],
        revision: Option<&str>,
    ) -> Result<TaskInfo> {
        if revision.is_some() && repos.len() != 1 {
            bail!(UserError(
                "A revision can only be specified when checking out a single repo.".to_owned()
            ));
        }
        let mut checkouts = Vec::with_capacity(repos.len());
        for (index, repo) in repos.iter().enumerate() {
            if repos[..index].contains(repo) {
                bail!(UserError(format!("Repo '{repo}' was specified twice.")));
            }
            checkouts.push(self.repos.get(repo)?);
        }

        let id = name.map_or_else(|| self.tasks.unused_id(), str::to_owned);
        let mut task = self.tasks.new_task(&id)?;
        for repo in checkouts {
            task = match self.tasks.checkout(runner, &id, repo, revision) {
                Ok(task) => task,
                Err(error) => {
                    let _ = self.tasks.delete_task(runner, &id);
                    return Err(error);
                }
            };
        }
        Ok(TaskInfo::new(task, false))
    }

    pub fn checkout(
        &mut self,
        runner: &Runner,
        task: Option<&str>,
        repo: &str,
        revision: Option<&str>,
    ) -> Result<TaskInfo> {
        let (id, running) = self.resolve_task(task)?;
        let running = self.is_running(&id, running)?;
        let repo = self.repos.get(repo)?;
        let task = self.tasks.checkout(runner, &id, repo, revision)?;
        Ok(TaskInfo::new(task, running))
    }

    pub fn drop_checkout(
        &mut self,
        runner: &Runner,
        task: Option<&str>,
        repo: &str,
    ) -> Result<TaskInfo> {
        let (id, running) = self.resolve_task(task)?;
        let running = self.is_running(&id, running)?;
        let task = self.tasks.drop_checkout(runner, &id, repo)?;
        Ok(TaskInfo::new(task, running))
    }

    pub fn open(&self, runner: &Runner, task: &str) -> Result<()> {
        let task = self.tasks.get(task)?;
        self.multiplexer.open(runner, task, &self.config.windows)
    }

    pub fn start(&self, runner: &Runner, task: &str, prompt: Option<&str>) -> Result<TaskInfo> {
        let task = self.tasks.get(task)?;
        let windows = &self.config.windows;
        let mut panes = windows.iter().flat_map(|window| &window.panes);
        if prompt.is_some() && !panes.any(Pane::is_agent) {
            bail!(UserError("No agent pane is configured.".to_owned()));
        }
        self.multiplexer.start(runner, task, windows, prompt)?;
        Ok(TaskInfo::new(task, true))
    }

    /// Close the session last so deleting the task sesh runs in still completes
    pub fn delete_task(&mut self, runner: &Runner, task: &str) -> Result<()> {
        self.tasks = Tasks::discover(&self.config.tasks_dir)?;
        let task = self.tasks.delete_task(runner, task)?;
        self.multiplexer.close(runner, &task)?;
        Ok(())
    }

    pub fn delete_session(&self, runner: &Runner, task: &str) -> Result<bool> {
        self.multiplexer.close(runner, self.tasks.get(task)?)
    }

    pub fn clone_repo(
        &mut self,
        runner: &Runner,
        repo_root: &str,
        url: &str,
        name: Option<&str>,
    ) -> Result<RepoInfo> {
        let repo = self.repos.clone_repo(runner, repo_root, url, name)?;
        Ok(RepoInfo::new(repo))
    }

    pub fn delete_repo(&mut self, repo: &str) -> Result<()> {
        let tasks = Tasks::discover(&self.config.tasks_dir)?;
        let users = tasks.tasks_using_repo(repo);
        if !users.is_empty() {
            bail!(UserError(format!(
                "Repo '{repo}' is checked out in: {}.",
                users.join(", ")
            )));
        }
        self.tasks = tasks;
        self.repos.delete_repo(repo)?;
        Ok(())
    }

    pub fn fetch(&self, runner: &Runner, repo: &str) -> Result<()> {
        self.repos.get(repo)?.fetch(runner)
    }

    pub fn revision_targets(&self, repo: &str) -> Result<Vec<String>> {
        self.repos.get(repo)?.revision_targets()
    }
}

fn check_disjoint(tasks_dir: &Path, repo_roots: &[PathBuf]) -> Result<()> {
    let tasks_dir = resolve_existing_prefix(tasks_dir)?;
    for root in repo_roots {
        if tasks_dir.starts_with(root) || root.starts_with(&tasks_dir) {
            bail!(UserError(format!(
                "tasks_dir {} overlaps repo_root {}",
                tasks_dir.display(),
                root.display()
            )));
        }
    }
    Ok(())
}

/// Canonicalize `path` or its deepest existing ancestor so non-existent `tasks_dir` paths still
/// catch symlinked overlaps
fn resolve_existing_prefix(path: &Path) -> Result<PathBuf> {
    let mut suffix = Vec::new();
    let mut current = path;
    loop {
        match current.canonicalize() {
            Ok(mut resolved) => {
                for component in suffix.into_iter().rev() {
                    resolved.push(component);
                }
                return Ok(resolved);
            }
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                let Some(name) = current.file_name() else {
                    return Ok(path.to_path_buf());
                };
                suffix.push(name.to_os_string());
                let Some(parent) = current.parent() else {
                    return Ok(path.to_path_buf());
                };
                current = parent;
            }
            Err(err) => return Err(err.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn rejects_overlapping_tasks_dir_and_repo_roots() -> Result<()> {
        let root = TempDir::new()?;
        let repo_root = root.path().join("projects");
        std::fs::create_dir(&repo_root)?;
        let canonical_root = repo_root.canonicalize()?;

        assert!(check_disjoint(&repo_root, std::slice::from_ref(&canonical_root)).is_err());
        assert!(
            check_disjoint(
                &repo_root.join("tasks"),
                std::slice::from_ref(&canonical_root)
            )
            .is_err()
        );
        assert!(check_disjoint(root.path(), std::slice::from_ref(&canonical_root)).is_err());
        assert!(
            check_disjoint(
                &root.path().join("tasks"),
                std::slice::from_ref(&canonical_root)
            )
            .is_ok()
        );
        Ok(())
    }
}
