use crate::command::{Runner, query};
use anyhow::Result;
use std::{fs, path::Path, process::Command, time::SystemTime};

const LOCAL_TRUNK: &str = r#"coalesce(bookmarks(exact:"main"), bookmarks(exact:"master"), bookmarks(exact:"trunk"), trunk())"#;
const TARGET_REVSET: &str =
    "present(@) | ancestors(immutable_heads().., 32) | bookmarks() | remote_bookmarks() | root()";

pub fn is_workspace(dir: &Path) -> bool {
    dir.join(".jj").is_dir()
}

/// `repo` is any workspace of the repo.
pub fn add_workspace(
    runner: &Runner,
    repo: &Path,
    name: &str,
    dir: &Path,
    revision: Option<&str>,
) -> Result<()> {
    // `workspace add` fails if the working copy of `repo` is stale
    runner.run(jj(repo).args(["workspace", "update-stale"]))?;
    runner.run(
        jj(repo)
            .args([
                "workspace",
                "add",
                "--name",
                name,
                "--colocate",
                "-r",
                revision.unwrap_or(LOCAL_TRUNK),
            ])
            .arg(dir),
    )?;
    Ok(())
}

pub fn forget_workspace(runner: &Runner, repo: &Path, name: &str) -> Result<()> {
    runner.run(jj(repo).args(["--ignore-working-copy", "workspace", "forget", name]))?;
    Ok(())
}

pub fn clone(runner: &Runner, url: &str, dir: &Path) -> Result<()> {
    // `--` keeps a URL starting with `-` from being read as a flag
    runner.run(
        Command::new("jj")
            .args(["git", "clone", "--colocate", "--", url])
            .arg(dir),
    )?;
    Ok(())
}

pub fn fetch(runner: &Runner, repo: &Path) -> Result<()> {
    runner.run(jj(repo).args(["--ignore-working-copy", "git", "fetch"]))?;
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
    let output = query(jj(repo).args([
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

/// When jj last recorded an operation, from when it last replaced the op heads of the repo in
/// `default_workspace`.
pub fn last_operation(default_workspace: &Path) -> Option<SystemTime> {
    fs::metadata(default_workspace.join(".jj/repo/op_heads/heads"))
        .and_then(|metadata| metadata.modified())
        .ok()
}

fn jj(repo: &Path) -> Command {
    let mut command = Command::new("jj");
    command.arg("-R").arg(repo);
    command
}
