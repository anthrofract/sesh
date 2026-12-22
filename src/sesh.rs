//! The tasks, repos and sessions that the CLI and TUI act on

use crate::{
    command::Runner,
    config::{Config, Pane, Window},
    error::UserError,
    multiplexer::{self, Multiplexer, Sessions},
    repo::{Repo, Repos, repo_name},
    task::{Task, Tasks},
};
use anyhow::{Result, bail};
use serde::Serialize;
use std::{
    collections::HashMap,
    env, io,
    path::{Path, PathBuf},
};

#[derive(Debug, Serialize)]
pub struct TaskInfo {
    pub id: String,
    pub title: Option<String>,
    pub path: PathBuf,
    pub running: bool,
    pub repos: Vec<CheckoutInfo>,
}

impl TaskInfo {
    fn new(task: &Task, running: bool) -> Self {
        Self {
            id: task.id().to_owned(),
            title: task.title().map(str::to_owned),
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
    pub running: bool,
}

impl RepoInfo {
    fn new(repo: &Repo, running: bool) -> Self {
        Self {
            name: repo.name().to_owned(),
            repo_root: repo.repo_root().to_path_buf(),
            path: repo.path().to_path_buf(),
            running,
        }
    }
}

#[derive(Debug, Serialize)]
#[serde(tag = "type")]
pub enum SessionInfo {
    #[serde(rename = "task")]
    Task(TaskInfo),
    #[serde(rename = "default")]
    Repo(RepoInfo),
}

enum SessionTarget<'a> {
    Task(&'a Task),
    Repo(&'a Repo),
}

impl SessionTarget<'_> {
    fn info(self, running: bool) -> SessionInfo {
        match self {
            Self::Task(task) => SessionInfo::Task(TaskInfo::new(task, running)),
            Self::Repo(repo) => SessionInfo::Repo(RepoInfo::new(repo, running)),
        }
    }

    fn path(&self) -> &Path {
        match self {
            Self::Task(task) => task.path(),
            Self::Repo(repo) => repo.path(),
        }
    }

    fn windows<'a>(&self, config: &'a Config) -> &'a [Window] {
        match self {
            Self::Task(_) => &config.windows,
            Self::Repo(_) => config.repo_windows(),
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
        check_session_names(&tasks, &repos)?;
        self.repos = repos;
        self.tasks = tasks;
        Ok(())
    }

    pub fn list(&self) -> Result<Vec<TaskInfo>> {
        let running = self.sessions_with_panes(&[], &[])?.running;
        Ok(self
            .tasks
            .list()
            .iter()
            .map(|task| TaskInfo::new(task, running.contains_key(task.id())))
            .collect())
    }

    pub fn show(&self, name: Option<&str>) -> Result<SessionInfo> {
        let (name, running) = self.resolve_name(name)?;
        Ok(self.resolve_session(&name)?.info(running))
    }

    pub fn list_repos(&self) -> Result<Vec<RepoInfo>> {
        let running = self.sessions_with_panes(&[], &[])?.running;
        let mut repos: Vec<_> = self
            .repos
            .list()
            .iter()
            .map(|repo| RepoInfo::new(repo, running.contains_key(repo.name())))
            .collect();
        repos.sort_unstable_by(|a, b| a.path.cmp(&b.path));
        Ok(repos)
    }

    pub fn sessions(&mut self) -> Result<Sessions> {
        let sessions =
            self.sessions_with_panes(&self.config.windows, self.config.repo_windows())?;
        for (name, session) in &sessions.running {
            if let Some(title) = &session.title
                && let Ok(task) = self.tasks.get_mut(name)
            {
                task.update_title(title);
            }
        }
        Ok(sessions)
    }

    fn sessions_with_panes(
        &self,
        task_windows: &[Window],
        repo_windows: &[Window],
    ) -> Result<Sessions> {
        self.multiplexer.sessions(
            self.tasks.list().iter().map(Task::id),
            self.repos.list().iter().map(Repo::name),
            task_windows,
            repo_windows,
        )
    }

    fn resolve_session(&self, name: &str) -> Result<SessionTarget<'_>> {
        if let Ok(task) = self.tasks.get(name) {
            return Ok(SessionTarget::Task(task));
        }
        if let Ok(repo) = self.repos.get(name) {
            return Ok(SessionTarget::Repo(repo));
        }
        bail!(UserError(format!("no task or repo named {name}")));
    }

    fn session_conflict(&self, name: &str) -> Option<(&'static str, &str)> {
        let session = multiplexer::session_name(name);
        session_entries(&self.tasks, &self.repos)
            .find(|(_, existing)| multiplexer::session_name(existing) == session)
    }

    fn resolve_name(&self, explicit: Option<&str>) -> Result<(String, bool)> {
        let sessions = self.sessions_with_panes(&[], &[])?;
        let name = match explicit {
            Some(name) => name.to_owned(),
            None if sessions.current_managed => sessions.current,
            None => {
                let cwd = env::current_dir()?;
                let id = self.tasks.task_for_dir(&cwd).ok_or_else(|| {
                    UserError(
                        "No name specified and not in a managed session or task directory."
                            .to_owned(),
                    )
                })?;
                id.to_owned()
            }
        };
        let running = sessions.running.contains_key(&name);
        Ok((name, running))
    }

    fn resolve_task(&self, explicit: Option<&str>) -> Result<(String, bool)> {
        let (id, running) = self.resolve_name(explicit)?;
        if self.repos.get(&id).is_ok() {
            bail!(UserError(format!(
                "'{id}' is a repo default session, not a task. Specify a task with --task."
            )));
        }
        Ok((id, running))
    }

    fn check_session_name(&self, kind: &str, name: &str) -> Result<()> {
        if let Some((other_kind, other)) = self.session_conflict(name)
            && (other_kind, other) != (kind, name)
        {
            let label = if kind == "task" { "Task" } else { "Repo" };
            bail!(UserError(format!(
                "{label} name '{name}' conflicts with {other_kind} '{other}'."
            )));
        }
        Ok(())
    }

    pub fn check_new_task(&self, id: &str) -> Result<()> {
        self.check_session_name("task", id)?;
        self.tasks.check_new_task(id)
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

        let id = match name {
            Some(id) => {
                self.check_session_name("task", id)?;
                id.to_owned()
            }
            None => self
                .tasks
                .unused_id(|id| self.session_conflict(id).is_some()),
        };
        let mut task = self.tasks.new_task(runner, &id)?;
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
        let task = self.tasks.drop_checkout(runner, &id, repo)?;
        Ok(TaskInfo::new(task, running))
    }

    pub fn open(&self, runner: &Runner, name: &str) -> Result<()> {
        let target = self.resolve_session(name)?;
        self.multiplexer
            .open(runner, name, target.path(), target.windows(&self.config))
    }

    pub fn check_prompt(&self, name: &str) -> Result<()> {
        check_agent(self.resolve_session(name)?.windows(&self.config))
    }

    pub fn start(&self, runner: &Runner, name: &str, prompt: Option<&str>) -> Result<SessionInfo> {
        let target = self.resolve_session(name)?;
        let windows = target.windows(&self.config);
        if prompt.is_some() {
            check_agent(windows)?;
        }
        self.multiplexer
            .start(runner, name, target.path(), windows, prompt)?;
        Ok(target.info(true))
    }

    /// Close the session last so deleting the task sesh runs in still completes
    pub fn delete_task(&mut self, runner: &Runner, task: &str) -> Result<()> {
        if self.repos.get(task).is_ok() {
            bail!(UserError(format!(
                "Cannot delete repo '{task}' default workspace."
            )));
        }
        self.tasks = Tasks::discover(&self.config.tasks_dir)?;
        let task = self.tasks.delete_task(runner, task)?;
        self.multiplexer.close(runner, task.id())?;
        Ok(())
    }

    pub fn delete_session(&self, runner: &Runner, name: &str) -> Result<bool> {
        self.resolve_session(name)?;
        self.multiplexer.close(runner, name)
    }

    pub fn check_repo_name(&self, name: &str) -> Result<()> {
        self.check_session_name("repo", name)?;
        self.repos.new_repo_index(name)?;
        Ok(())
    }

    pub fn clone_repo(
        &mut self,
        runner: &Runner,
        repo_root: &str,
        url: &str,
        name: Option<&str>,
    ) -> Result<RepoInfo> {
        self.check_session_name("repo", name.unwrap_or_else(|| repo_name(url)))?;
        let repo = self.repos.clone_repo(runner, repo_root, url, name)?;
        Ok(RepoInfo::new(repo, false))
    }

    pub fn revision_targets(&self, repo: &str) -> Result<Vec<String>> {
        self.repos.get(repo)?.revision_targets()
    }
}

fn check_agent(windows: &[Window]) -> Result<()> {
    if !windows
        .iter()
        .flat_map(|window| &window.panes)
        .any(Pane::is_agent)
    {
        bail!(UserError("No agent pane is configured.".to_owned()));
    }
    Ok(())
}

fn session_entries<'a>(
    tasks: &'a Tasks,
    repos: &'a Repos,
) -> impl Iterator<Item = (&'static str, &'a str)> {
    repos
        .list()
        .iter()
        .map(|repo| ("repo", repo.name()))
        .chain(tasks.list().iter().map(|task| ("task", task.id())))
}

fn check_session_names(tasks: &Tasks, repos: &Repos) -> Result<()> {
    let mut seen: HashMap<String, (&str, &str)> = HashMap::new();
    for (kind, id) in session_entries(tasks, repos) {
        let name = multiplexer::session_name(id);
        if let Some((other_kind, other)) = seen.insert(name, (kind, id)) {
            bail!(UserError(format!(
                "{kind} '{id}' conflicts with {other_kind} '{other}' session name"
            )));
        }
    }
    Ok(())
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

    #[test]
    fn rejects_colliding_task_and_repo_session_names() -> Result<()> {
        let root = TempDir::new()?;
        let repo_root = root.path().join("projects");
        let tasks_dir = root.path().join("tasks");
        std::fs::create_dir_all(repo_root.join("foo.bar/.jj/repo"))?;
        std::fs::create_dir_all(tasks_dir.join("foo_bar"))?;
        let repos = Repos::discover(&[repo_root])?;
        let tasks = Tasks::discover(&tasks_dir)?;
        assert!(
            check_session_names(&tasks, &repos)
                .unwrap_err()
                .is::<UserError>()
        );
        Ok(())
    }
}
