use crate::{
    command::{Runner, query},
    error::UserError,
};
use ansi_to_tui::IntoText;
use anyhow::Result;
use std::{fs, path::Path, process::Command, time::SystemTime};

pub const DEFAULT_REVISION: &str = "trunk()";

const TARGET_REVSET: &str =
    "present(@) | ancestors(immutable_heads().., 32) | bookmarks() | remote_bookmarks() | root()";

pub fn is_repo(dir: &Path) -> bool {
    dir.join(".jj").join("repo").is_dir()
}

pub fn is_secondary_workspace(dir: &Path) -> bool {
    dir.join(".jj").join("repo").is_file()
}

pub fn add_workspace(
    runner: &Runner,
    repo: &Path,
    dir: &Path,
    name: &str,
    revision: Option<&str>,
) -> Result<()> {
    let mut command = jj(runner, Some(repo));
    command.args([
        "workspace",
        "add",
        &format!("--name={name}"),
        &format!("--revision={}", revision.unwrap_or(DEFAULT_REVISION)),
    ]);
    if let Err(err) = runner.run(command.arg(dir)) {
        if !is_stale_workspace(&err) {
            return Err(err);
        }
        runner.run(jj(runner, Some(repo)).args(["workspace", "update-stale"]))?;
        runner.run(&mut command)?;
    }
    Ok(())
}

fn is_stale_workspace(err: &anyhow::Error) -> bool {
    let Some(UserError(stderr)) = err.downcast_ref() else {
        return false;
    };
    stderr.to_text().is_ok_and(|text| {
        text.to_string()
            .contains("Run `jj workspace update-stale` to ")
    })
}

pub fn forget_workspace(runner: &Runner, repo: &Path, name: &str) -> Result<()> {
    runner.run(jj(runner, Some(repo)).args([
        "--ignore-working-copy",
        "workspace",
        "forget",
        "--",
        name,
    ]))?;
    Ok(())
}

pub fn clone(runner: &Runner, url: &str, dir: &Path) -> Result<()> {
    // `--` keeps a URL starting with `-` from being read as a flag
    runner.run(jj(runner, None).args(["git", "clone", "--", url]).arg(dir))?;
    Ok(())
}

pub fn fetch(runner: &Runner, repo: &Path) -> Result<()> {
    runner.run(jj(runner, Some(repo)).args(["--ignore-working-copy", "git", "fetch"]))?;
    Ok(())
}

pub fn revision_targets(repo: &Path) -> Result<Vec<String>> {
    let template = concat!(
        r#"change_id.shortest(8) ++ "\n""#,
        r#" ++ commit_id.shortest(8) ++ "\n""#,
        r#" ++ local_bookmarks.map(|b| b.name()).join("\n") ++ "\n""#,
        r#" ++ remote_bookmarks.filter(|b| b.remote() != "git").map(|b| b.name() ++ "@" ++ b.remote()).join("\n") ++ "\n""#,
        r#" ++ tags.map(|t| t.name()).join("\n") ++ "\n""#,
        r#" ++ working_copies.map(|w| w).join("\n") ++ "\n""#,
    );
    let output = query(Command::new("jj").arg("-R").arg(repo).args([
        "--ignore-working-copy",
        "--color=never",
        "log",
        "--no-graph",
        "--revisions",
        TARGET_REVSET,
        "-T",
        template,
    ]))?;
    let mut targets: Vec<String> = output
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect();
    targets.sort();
    targets.dedup();
    Ok(targets)
}

/// When jj last replaced the op heads of `repo`
pub fn last_operation(repo: &Path) -> Option<SystemTime> {
    fs::metadata(repo.join(".jj/repo/op_heads/heads"))
        .and_then(|metadata| metadata.modified())
        .ok()
}

fn jj(runner: &Runner, repo: Option<&Path>) -> Command {
    let mut command = Command::new("jj");
    if runner.is_reporting() {
        command.args(["--color", "always"]);
    }
    if let Some(repo) = repo {
        command.arg("-R").arg(repo);
    }
    command
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    use tempfile::TempDir;

    #[test]
    fn adds_a_workspace_from_a_stale_parent() -> Result<()> {
        let root = TempDir::new()?;
        let parent = root.path().join("parent");
        let child = root.path().join("child");
        let destination = root.path().join("destination");
        query(Command::new("jj").args(["git", "init"]).arg(&parent))?;
        let add = |repo: &Path, dir: &Path, name: &str| {
            Runner::with_progress(
                |runner| add_workspace(runner, repo, dir, name, Some("@")),
                Duration::from_millis(80),
                |_| Ok(()),
            )
        };

        let (commands, result) = add(&parent, &child, "child");
        result?;
        assert_eq!(commands.len(), 1);

        // Rewriting the parent rebases the child's commit without updating its files
        fs::write(parent.join("file"), "from parent")?;
        query(
            Command::new("jj")
                .arg("-R")
                .arg(&parent)
                .args(["util", "snapshot"]),
        )?;
        let (commands, result) = add(&child, &destination, "destination");
        result?;
        assert_eq!(commands.len(), 3);
        assert!(commands[1].command.ends_with("workspace update-stale"));
        assert_eq!(commands[0].command, commands[2].command);
        assert_eq!(fs::read_to_string(destination.join("file"))?, "from parent");
        Ok(())
    }
}
