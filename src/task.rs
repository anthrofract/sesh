use crate::{command::Runner, error::UserError, jj, repo::Repo};
use anyhow::{Context, Result, bail};
use rand::seq::IndexedRandom;
use std::{
    fs, io,
    path::{Component, Path, PathBuf},
    process::Command,
};

const TITLE_FILE: &str = "task-title.txt";
const METADATA_DIR: &str = ".sesh";

#[derive(Debug, Default)]
pub struct Tasks {
    tasks_dir: PathBuf,
    tasks: Vec<Task>,
}

#[derive(Debug)]
pub struct Task {
    id: String,
    path: PathBuf,
    title: Option<String>,
    repos: Vec<String>,
}

impl Tasks {
    pub fn discover(tasks_dir: &Path) -> Result<Self> {
        let tasks_dir = match tasks_dir.canonicalize() {
            Ok(path) => path,
            Err(err) if err.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    tasks_dir: tasks_dir.to_path_buf(),
                    tasks: Vec::new(),
                });
            }
            Err(err) => {
                return Err(err).with_context(|| format!("failed to read {}", tasks_dir.display()));
            }
        };
        if !tasks_dir.is_dir() {
            bail!(UserError(format!(
                "{} is not a directory",
                tasks_dir.display()
            )));
        }
        let mut tasks = Vec::new();
        for entry in fs::read_dir(&tasks_dir)? {
            let entry = entry?;
            if !entry.file_type()?.is_dir() {
                continue;
            }
            let path = entry.path();
            let id = dir_name(&path)?;
            let mut title = None;
            let mut repos = Vec::new();
            for child in
                fs::read_dir(&path).with_context(|| format!("failed to read {}", path.display()))?
            {
                let child = child?;
                if !child.file_type()?.is_dir() {
                    continue;
                }
                let path = child.path();
                if path.ends_with(METADATA_DIR) {
                    title = fs::read_to_string(path.join(TITLE_FILE)).ok();
                } else if jj::is_secondary_workspace(&path) {
                    repos.push(dir_name(&path)?);
                }
            }
            repos.sort_unstable();
            tasks.push(Task {
                id,
                path,
                title,
                repos,
            });
        }
        tasks.sort_unstable_by(|a, b| a.id.cmp(&b.id));
        Ok(Self { tasks_dir, tasks })
    }

    pub fn list(&self) -> &[Task] {
        &self.tasks
    }

    fn index(&self, id: &str) -> Result<usize> {
        self.tasks
            .binary_search_by(|task| task.id().cmp(id))
            .map_err(|_| UserError(format!("no task named {id}")).into())
    }

    pub fn get(&self, id: &str) -> Result<&Task> {
        Ok(&self.tasks[self.index(id)?])
    }

    pub fn get_mut(&mut self, id: &str) -> Result<&mut Task> {
        let index = self.index(id)?;
        Ok(&mut self.tasks[index])
    }

    pub fn unused_id(&self, taken: impl Fn(&str) -> bool) -> String {
        let words = bip39::Language::English.word_list();
        let mut rng = rand::rng();
        let mut word = || words.choose(&mut rng).expect("the word list isn't empty");
        loop {
            let id = format!("{}-{}", word(), word());
            if self
                .tasks
                .binary_search_by(|task| task.id.cmp(&id))
                .is_err()
                && !taken(&id)
            {
                return id;
            }
        }
    }

    fn new_task_index(&self, id: &str) -> Result<usize> {
        if Path::new(id).file_name() != Some(id.as_ref())
            || id.starts_with('-')
            || id.contains(['.', ':', '$'])
        {
            bail!(UserError(format!(
                "Invalid task id '{id}': must be a single directory name without '.', ':', '$', or a leading '-'."
            )));
        }
        match self.tasks.binary_search_by(|task| task.id().cmp(id)) {
            Ok(_) => bail!(UserError(format!("Task '{id}' already exists."))),
            Err(index) => Ok(index),
        }
    }

    pub fn check_new_task(&self, id: &str) -> Result<()> {
        self.new_task_index(id)?;
        let path = self.tasks_dir.join(id);
        if path.try_exists()? {
            bail!(UserError(format!("'{}' already exists.", path.display())));
        }
        Ok(())
    }

    pub fn new_task(&mut self, runner: &Runner, id: &str) -> Result<&Task> {
        let index = self.new_task_index(id)?;
        fs::create_dir_all(&self.tasks_dir)?;
        self.tasks_dir = self.tasks_dir.canonicalize()?;
        let path = self.tasks_dir.join(id);
        runner.run(Command::new("mkdir").arg(&path))?;
        self.tasks.insert(
            index,
            Task {
                id: id.to_owned(),
                path,
                title: None,
                repos: Vec::new(),
            },
        );
        Ok(&self.tasks[index])
    }

    pub fn checkout(
        &mut self,
        runner: &Runner,
        task_id: &str,
        repo: &Repo,
        revision: Option<&str>,
    ) -> Result<&Task> {
        let task = self.get_mut(task_id)?;
        let name = repo.name();
        let path = task.available_checkout_path(name)?;
        if let Err(err) = jj::add_workspace(runner, repo.path(), &path, task_id, revision) {
            if jj::is_secondary_workspace(&path) {
                let _ = jj::forget_workspace(runner, &path, task_id);
                let _ = fs::remove_dir_all(&path);
            }
            return Err(err);
        }
        task.repos.push(name.to_owned());
        task.repos.sort_unstable();
        Ok(task)
    }

    pub fn drop_checkout(&mut self, runner: &Runner, task_id: &str, repo: &str) -> Result<&Task> {
        let task = self.get_mut(task_id)?;
        let index = task
            .repos
            .iter()
            .position(|name| name == repo)
            .ok_or_else(|| UserError(format!("Task '{task_id}' has no checkout of '{repo}'.")))?;
        let path = task.checkout_path(repo);
        jj::forget_workspace(runner, &path, task_id)?;
        fs::remove_dir_all(&path)
            .with_context(|| format!("failed to delete {}", path.display()))?;
        task.repos.remove(index);
        Ok(task)
    }

    pub fn delete_task(&mut self, runner: &Runner, task_id: &str) -> Result<Task> {
        let index = self.index(task_id)?;
        let task = &self.tasks[index];
        for repo in &task.repos {
            jj::forget_workspace(runner, &task.checkout_path(repo), task_id)?;
        }
        fs::remove_dir_all(&task.path)
            .with_context(|| format!("failed to delete {}", task.path.display()))?;
        Ok(self.tasks.remove(index))
    }

    pub fn task_for_dir(&self, dir: &Path) -> Option<&str> {
        let dir = dir.canonicalize().ok()?;
        let relative = dir.strip_prefix(&self.tasks_dir).ok()?;
        let Component::Normal(name) = relative.components().next()? else {
            return None;
        };
        self.get(name.to_str()?).ok().map(Task::id)
    }
}

impl Task {
    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn title(&self) -> Option<&str> {
        self.title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }

    pub fn update_title(&mut self, title: &str) {
        let title = title.trim();
        if title.is_empty() || self.title() == Some(title) {
            return;
        }
        self.title = Some(title.to_owned());

        // A failed save shouldn't hide the live title or interrupt the session
        let dir = self.path.join(METADATA_DIR);
        if dir.symlink_metadata().is_ok_and(|m| m.is_dir()) || fs::create_dir(&dir).is_ok() {
            let file = dir.join(TITLE_FILE);
            if !file.is_symlink() {
                let _ = fs::write(file, title);
            }
        }
    }

    pub fn repos(&self) -> &[String] {
        &self.repos
    }

    pub fn checkout_path(&self, repo: &str) -> PathBuf {
        self.path.join(repo)
    }

    pub fn available_checkout_path(&self, repo: &str) -> Result<PathBuf> {
        if self.has_repo(repo) {
            bail!(UserError(format!(
                "Task '{}' already has repo '{repo}' checked out.",
                self.id
            )));
        }
        let path = self.checkout_path(repo);
        if path.try_exists()? {
            bail!(UserError(format!("'{}' already exists.", path.display())));
        }
        Ok(path)
    }

    pub fn has_repo(&self, repo: &str) -> bool {
        self.repos.iter().any(|name| name == repo)
    }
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
    use crate::{command::query, repo::Repos};
    use tempfile::TempDir;

    #[test]
    fn discovers_tasks_and_only_their_direct_secondary_workspaces() -> Result<()> {
        let root = TempDir::new()?;
        let dir = root.path().join("tasks");
        assert!(Tasks::discover(&dir)?.list().is_empty());
        assert!(!dir.exists());
        for name in ["empty", "fix/scratch", "fix/local/.jj/repo"] {
            fs::create_dir_all(dir.join(name))?;
        }
        for name in ["fix/sui", "fix/hashi", "docs/sui", "fix/scratch/nested"] {
            let jj = dir.join(name).join(".jj");
            fs::create_dir_all(&jj)?;
            fs::write(jj.join("repo"), "/source/.jj/repo")?;
        }
        fs::write(dir.join(".DS_Store"), "")?;
        fs::write(dir.join("fix/notes"), "")?;
        let tasks = Tasks::discover(&dir)?;
        let ids: Vec<_> = tasks.list().iter().map(Task::id).collect();
        assert_eq!(ids, ["docs", "empty", "fix"]);
        assert!(tasks.get("empty")?.repos().is_empty());
        let fix = tasks.get("fix")?;
        assert_eq!(fix.repos(), ["hashi", "sui"]);
        assert_eq!(fix.checkout_path("hashi"), fix.path().join("hashi"));
        assert!(Tasks::discover(&dir.join(".DS_Store")).is_err());
        Ok(())
    }

    #[test]
    fn creates_empty_tasks_in_order_and_rejects_invalid_or_taken_ids() -> Result<()> {
        let root = TempDir::new()?;
        let dir = root.path().join("subdir/tasks");
        let runner = Runner::default();
        let mut tasks = Tasks::discover(&dir)?;
        for id in [
            "",
            ".",
            "..",
            "a/b",
            "../outside",
            "/absolute",
            "name/",
            "-draft",
            "--draft",
            "fix.1",
            "fix:1",
            "fix$1",
        ] {
            assert!(
                tasks.new_task(&runner, id).unwrap_err().is::<UserError>(),
                "{id}"
            );
        }
        let task = tasks.new_task(&runner, "fix")?;
        assert_eq!(task.path(), dir.canonicalize()?.join("fix"));
        assert!(task.path().is_dir());
        assert!(task.repos().is_empty());
        assert_eq!(tasks.task_for_dir(&dir.join("fix")), Some("fix"));
        assert!(
            tasks
                .new_task(&runner, "fix")
                .unwrap_err()
                .is::<UserError>()
        );
        fs::write(dir.join("notes"), "contents")?;
        assert!(
            tasks
                .new_task(&runner, "notes")
                .unwrap_err()
                .is::<UserError>()
        );
        tasks.new_task(&runner, "docs")?;
        let ids: Vec<_> = tasks.list().iter().map(Task::id).collect();
        assert_eq!(ids, ["docs", "fix"]);
        let id = tasks.unused_id(|_| false);
        let (first, second) = id.split_once('-').unwrap();
        let words = bip39::Language::English.word_list();
        assert!(words.contains(&first) && words.contains(&second));
        tasks.new_task(&runner, &id)?;
        Ok(())
    }

    #[test]
    fn persists_only_changed_nonempty_task_titles() -> Result<()> {
        let root = TempDir::new()?;
        let dir = root.path().join("fix");
        fs::create_dir(&dir)?;
        let mut tasks = Tasks::discover(root.path())?;
        let task = tasks.get_mut("fix")?;
        assert_eq!(task.title(), None);
        task.update_title(" ");
        assert!(!dir.join(".sesh").exists());

        task.update_title("Fix discovery");
        let file = dir.join(".sesh/task-title.txt");
        fs::File::open(&file)?.set_modified(std::time::UNIX_EPOCH)?;
        let mut tasks = Tasks::discover(root.path())?;
        let task = tasks.get_mut("fix")?;
        assert_eq!(task.title(), Some("Fix discovery"));
        task.update_title("Fix discovery");
        task.update_title("");
        assert_eq!(file.metadata()?.modified()?, std::time::UNIX_EPOCH);

        task.update_title("Fix task discovery");
        assert_eq!(fs::read_to_string(file)?, "Fix task discovery");
        Ok(())
    }

    fn init_repos(root: &Path) -> Result<Repos> {
        let dir = root.join("repos");
        fs::create_dir(&dir)?;
        for name in ["hashi", "sui"] {
            query(Command::new("jj").args(["git", "init"]).arg(dir.join(name)))?;
        }
        Repos::discover(&[dir])
    }

    fn workspaces(repo: &Repo) -> Result<String> {
        query(Command::new("jj").arg("-R").arg(repo.path()).args([
            "workspace",
            "list",
            "-T",
            r#"name ++ "\n""#,
        ]))
    }

    fn commit_id(path: &Path, revision: &str) -> Result<String> {
        query(Command::new("jj").arg("-R").arg(path).args([
            "log",
            "--no-graph",
            "-r",
            revision,
            "-T",
            "commit_id",
        ]))
    }

    #[test]
    fn checks_out_task_workspaces_from_trunk_or_an_explicit_revision() -> Result<()> {
        let root = TempDir::new()?;
        let repos = init_repos(root.path())?;
        let runner = Runner::default();
        let dir = root.path().join("tasks");
        let mut tasks = Tasks::discover(&dir)?;
        tasks.new_task(&runner, "fix")?;
        let sui = repos.get("sui")?;
        let hashi = repos.get("hashi")?;
        fs::write(sui.path().join("local"), "not in trunk")?;
        let task = tasks.checkout(&runner, "fix", sui, None)?;
        let sui_checkout = task.checkout_path("sui");
        assert_eq!(sui_checkout, task.path().join("sui"));
        assert!(jj::is_secondary_workspace(&sui_checkout));
        assert!(workspaces(sui)?.lines().any(|name| name == "fix"));
        assert_eq!(
            commit_id(&sui_checkout, "@-")?,
            commit_id(sui.path(), "trunk()")?
        );
        assert!(!sui_checkout.join("local").exists());
        let err = tasks.checkout(&runner, "fix", sui, None).unwrap_err();
        assert!(err.is::<UserError>());

        fs::write(hashi.path().join("local"), "explicit revision")?;
        let target = commit_id(hashi.path(), "@")?;
        let task = tasks.checkout(&runner, "fix", hashi, Some("@"))?;
        assert_eq!(task.repos(), ["hashi", "sui"]);
        let hashi_checkout = task.checkout_path("hashi");
        assert_eq!(commit_id(&hashi_checkout, "@-")?, target);
        assert_eq!(
            fs::read_to_string(hashi_checkout.join("local"))?,
            "explicit revision"
        );
        let nested = hashi_checkout.join("src/nested");
        fs::create_dir_all(&nested)?;
        assert_eq!(tasks.task_for_dir(&nested), Some("fix"));
        assert_eq!(tasks.task_for_dir(&dir.join("fix")), Some("fix"));
        assert_eq!(tasks.task_for_dir(&dir), None);
        assert_eq!(tasks.task_for_dir(sui.path()), None);
        Ok(())
    }

    #[test]
    fn rejects_checkout_over_an_existing_directory() -> Result<()> {
        let root = TempDir::new()?;
        let repos = init_repos(root.path())?;
        let mut tasks = Tasks::discover(&root.path().join("tasks"))?;
        let runner = Runner::default();
        let path = tasks.new_task(&runner, "fix")?.path().join("hashi");
        fs::create_dir(&path)?;
        let err = tasks
            .checkout(&runner, "fix", repos.get("hashi")?, None)
            .unwrap_err();
        assert!(err.is::<UserError>());
        assert!(tasks.get("fix")?.repos().is_empty());
        assert!(!path.join(".jj").exists());
        Ok(())
    }

    #[test]
    fn drops_a_checkout_after_its_repo_root_is_unconfigured() -> Result<()> {
        let root = TempDir::new()?;
        let repos = init_repos(root.path())?;
        let runner = Runner::default();
        let mut tasks = Tasks::discover(&root.path().join("tasks"))?;
        tasks.new_task(&runner, "fix")?;
        let hashi = repos.get("hashi")?;
        let sui = repos.get("sui")?;
        tasks.checkout(&runner, "fix", hashi, None)?;
        tasks.checkout(&runner, "fix", sui, None)?;
        let task = tasks.drop_checkout(&runner, "fix", "hashi")?;
        assert!(!task.has_repo("hashi"));
        assert!(!task.path().join("hashi").exists());
        assert_eq!(workspaces(hashi)?.trim(), "default");
        assert!(task.has_repo("sui"));
        assert!(jj::is_secondary_workspace(&task.path().join("sui")));
        assert!(workspaces(sui)?.lines().any(|name| name == "fix"));
        let err = tasks.drop_checkout(&runner, "fix", "hashi").unwrap_err();
        assert!(err.is::<UserError>());
        Ok(())
    }

    #[test]
    fn deleting_a_task_forgets_all_its_workspaces_and_removes_the_directory() -> Result<()> {
        let root = TempDir::new()?;
        let repos = init_repos(root.path())?;
        let runner = Runner::default();
        let dir = root.path().join("tasks");
        let mut tasks = Tasks::discover(&dir)?;
        let task = tasks.new_task(&runner, "fix")?;
        fs::write(task.path().join("notes"), "notes")?;
        for repo in repos.list() {
            tasks.checkout(&runner, "fix", repo, None)?;
        }
        let mut tasks = Tasks::discover(&dir)?;
        let deleted = tasks.delete_task(&runner, "fix")?;
        assert_eq!(deleted.id(), "fix");
        assert!(!deleted.path().exists());
        assert!(tasks.get("fix").unwrap_err().is::<UserError>());
        for repo in repos.list() {
            assert_eq!(workspaces(repo)?.trim(), "default");
        }
        Ok(())
    }
}
