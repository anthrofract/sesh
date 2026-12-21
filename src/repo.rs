use crate::{command::Runner, error::UserError, jj};
use anyhow::{Context, Result, bail};
use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::SystemTime,
};

#[derive(Debug, Default)]
pub struct Repos {
    repo_roots: Vec<PathBuf>,
    repos: Vec<Repo>,
}

#[derive(Debug)]
pub struct Repo {
    name: String,
    path: PathBuf,
}

impl Repos {
    pub fn discover(repo_roots: &[PathBuf]) -> Result<Self> {
        let mut repos = Vec::new();
        let mut roots = Vec::with_capacity(repo_roots.len());
        let mut seen_paths = HashMap::new();
        for root in repo_roots {
            let root = root
                .canonicalize()
                .with_context(|| format!("failed to read {}", root.display()))?;
            let entries = fs::read_dir(&root)
                .with_context(|| format!("failed to read {}", root.display()))?;
            for entry in entries {
                let entry = entry?;
                let path = entry.path();
                if !jj::is_repo(&path) {
                    continue;
                }
                let canonical = path
                    .canonicalize()
                    .with_context(|| format!("failed to read {}", path.display()))?;
                if let Some(other) = seen_paths.insert(canonical, path.clone()) {
                    bail!(UserError(format!(
                        "repos {} and {} point to the same directory",
                        other.display(),
                        path.display()
                    )));
                }
                let name = entry.file_name().into_string().map_err(|_| {
                    UserError(format!("{} is not a valid UTF-8 name", path.display()))
                })?;
                repos.push(Repo { name, path });
            }
            roots.push(root);
        }
        repos.sort_unstable_by(|a, b| a.name.cmp(&b.name));
        for [a, b] in repos.array_windows() {
            if a.name == b.name {
                bail!(UserError(format!(
                    "repo {} exists in both {} and {}",
                    a.name,
                    a.path.display(),
                    b.path.display()
                )));
            }
        }
        Ok(Self {
            repo_roots: roots,
            repos,
        })
    }

    pub fn clone_repo(
        &mut self,
        runner: &Runner,
        repo_root: &str,
        url: &str,
        name: Option<&str>,
    ) -> Result<&Repo> {
        let root = self
            .repo_roots
            .iter()
            .find(|path| path.file_name() == Some(repo_root.as_ref()))
            .ok_or_else(|| UserError(format!("No repo root named '{repo_root}'.")))?;
        let name = name.unwrap_or_else(|| repo_name(url));
        if Path::new(name).file_name() != Some(name.as_ref()) {
            bail!(UserError(format!(
                "Invalid repo name '{name}': it must be a single directory name."
            )));
        }
        let index = match self.repos.binary_search_by(|repo| repo.name().cmp(name)) {
            Ok(index) => bail!(UserError(format!(
                "Repo '{name}' already exists in '{}'.",
                self.repos[index].path.display()
            ))),
            Err(index) => index,
        };
        let path = root.join(name);
        if path.try_exists()? {
            bail!(UserError(format!("'{}' already exists.", path.display())));
        }
        jj::clone(runner, url, &path)
            .map_err(|err| UserError(format!("Failed to clone '{url}'.\n{err}")))?;
        self.repos.insert(
            index,
            Repo {
                name: name.to_owned(),
                path,
            },
        );
        Ok(&self.repos[index])
    }

    fn index(&self, name: &str) -> Result<usize> {
        self.repos
            .binary_search_by(|repo| repo.name().cmp(name))
            .map_err(|_| UserError(format!("no repo named {name}")).into())
    }

    pub fn get(&self, name: &str) -> Result<&Repo> {
        Ok(&self.repos[self.index(name)?])
    }

    pub fn delete_repo(&mut self, name: &str) -> Result<Repo> {
        let index = self.index(name)?;
        let path = self.repos[index].path();
        fs::remove_dir_all(path).with_context(|| format!("failed to delete {}", path.display()))?;
        Ok(self.repos.remove(index))
    }

    pub fn list(&self) -> &[Repo] {
        &self.repos
    }

    pub fn repo_roots(&self) -> &[PathBuf] {
        &self.repo_roots
    }
}

impl Repo {
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn repo_root(&self) -> &Path {
        self.path.parent().expect("repo is inside a repo root")
    }

    pub fn last_operation(&self) -> Option<SystemTime> {
        jj::last_operation(&self.path)
    }

    pub fn revision_targets(&self) -> Result<Vec<String>> {
        jj::revision_targets(&self.path)
    }

    pub fn fetch(&self, runner: &Runner) -> Result<()> {
        jj::fetch(runner, &self.path)
    }
}

/// `hashi` for `git@github.com:org/hashi.git`
pub fn repo_name(url: &str) -> &str {
    let name = Path::new(url)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or(url);
    name.strip_suffix(".git").unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::query;
    use std::process::Command;
    use tempfile::TempDir;

    #[test]
    fn discovers_only_flat_repos() -> Result<()> {
        let root = TempDir::new()?;
        for dir in [
            "hashi/.jj/repo",
            "nested/default/.jj/repo",
            "plain",
            "child/.jj",
        ] {
            fs::create_dir_all(root.path().join(dir))?;
        }
        fs::write(root.path().join("child/.jj/repo"), "../../hashi/.jj/repo")?;
        let repos = Repos::discover(&[root.path().join(".")])?;
        let root = root.path().canonicalize()?;
        assert_eq!(repos.repo_roots(), std::slice::from_ref(&root));
        assert_eq!(repos.list().len(), 1);
        let repo = repos.get("hashi")?;
        assert_eq!(repo.path(), root.join("hashi"));
        assert_eq!(repo.repo_root(), root);
        Ok(())
    }

    #[test]
    fn rejects_duplicate_repo_names_across_roots() -> Result<()> {
        let root = TempDir::new()?;
        let roots = [root.path().join("work"), root.path().join("personal")];
        for dir in &roots {
            fs::create_dir_all(dir.join("hashi/.jj/repo"))?;
        }
        assert!(Repos::discover(&roots).unwrap_err().is::<UserError>());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlinked_repo_aliases() -> Result<()> {
        let root = TempDir::new()?;
        let real = root.path().join("real");
        fs::create_dir_all(real.join(".jj/repo"))?;
        std::os::unix::fs::symlink(&real, root.path().join("alias"))?;
        assert!(
            Repos::discover(&[root.path().to_path_buf()])
                .unwrap_err()
                .is::<UserError>()
        );
        Ok(())
    }

    fn init(path: &Path) -> Result<()> {
        query(
            Command::new("jj")
                .args(["git", "init", "--colocate"])
                .arg(path),
        )?;
        Ok(())
    }

    #[test]
    fn clones_into_the_root_and_rejects_collisions() -> Result<()> {
        let root = TempDir::new()?;
        let source = root.path().join("hashi.git");
        init(&source)?;
        let url = source.to_str().unwrap();
        let work = root.path().join("work");
        fs::create_dir_all(work.join("occupied"))?;
        let mut repos = Repos::discover(std::slice::from_ref(&work))?;
        let runner = Runner::default();
        let repo = repos.clone_repo(&runner, "work", url, None)?;
        assert_eq!(repo.name(), "hashi");
        assert_eq!(repo.path(), work.canonicalize()?.join("hashi"));
        assert!(jj::is_repo(repo.path()));
        assert_eq!(Repos::discover(&[work])?.get("hashi")?.path(), repo.path());
        for (root, name) in [
            ("work", None),
            ("work", Some("../x")),
            ("work", Some("")),
            ("work", Some("occupied")),
            ("nope", Some("x")),
        ] {
            let err = repos.clone_repo(&runner, root, url, name).unwrap_err();
            assert!(err.is::<UserError>());
        }
        Ok(())
    }

    #[test]
    fn fetches_remote_bookmarks() -> Result<()> {
        let root = TempDir::new()?;
        let source = root.path().join("source");
        init(&source)?;
        let work = root.path().join("work");
        fs::create_dir(&work)?;
        let mut repos = Repos::discover(&[work])?;
        let runner = Runner::default();
        let repo = repos.clone_repo(&runner, "work", source.to_str().unwrap(), Some("hashi"))?;
        assert_eq!(repo.name(), "hashi");
        let jj = |args: &[&str]| query(Command::new("jj").arg("-R").arg(&source).args(args));
        jj(&["describe", "-m", "upstream commit"])?;
        jj(&["bookmark", "create", "fetched-branch", "-r", "@"])?;
        let target = "fetched-branch@origin".to_owned();
        assert!(!repo.revision_targets()?.contains(&target));
        repo.fetch(&runner)?;
        assert!(repo.revision_targets()?.contains(&target));
        Ok(())
    }

    #[test]
    fn suggests_bookmarks_and_commit_and_change_ids() -> Result<()> {
        let root = TempDir::new()?;
        let path = root.path().join("hashi");
        init(&path)?;
        let jj = |args: &[&str]| query(Command::new("jj").arg("-R").arg(&path).args(args));
        jj(&["describe", "-m", "target commit"])?;
        jj(&["bookmark", "create", "feature/topic", "-r", "@"])?;
        jj(&["new"])?;
        let repos = Repos::discover(&[root.path().to_path_buf()])?;
        let targets = repos.get("hashi")?.revision_targets()?;
        assert!(targets.contains(&"feature/topic".to_owned()));
        for template in ["change_id.shortest(8)", "commit_id.shortest(8)"] {
            let id = jj(&["log", "--no-graph", "-r", "feature/topic", "-T", template])?;
            assert!(targets.contains(&id), "{targets:?}");
        }
        Ok(())
    }

    #[test]
    fn deletes_only_the_named_repo() -> Result<()> {
        let root = TempDir::new()?;
        for name in ["hashi", "sui"] {
            fs::create_dir_all(root.path().join(name).join(".jj/repo"))?;
        }
        let mut repos = Repos::discover(&[root.path().to_path_buf()])?;
        let removed = repos.delete_repo("hashi")?;
        assert_eq!(removed.name(), "hashi");
        assert!(!removed.path().exists());
        assert!(repos.get("hashi").unwrap_err().is::<UserError>());
        assert!(repos.delete_repo("hashi").unwrap_err().is::<UserError>());
        assert!(jj::is_repo(repos.get("sui")?.path()));
        Ok(())
    }
}
