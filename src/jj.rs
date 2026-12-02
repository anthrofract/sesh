use crate::command::run_captured;
use anyhow::Result;
use std::{path::Path, process::Command};

pub fn is_workspace(dir: &Path) -> bool {
    dir.join(".jj").is_dir()
}

/// `repo` is any workspace of the repo.
pub fn add_workspace(repo: &Path, name: &str, dir: &Path) -> Result<()> {
    run_captured(
        jj(repo)
            .args([
                "workspace",
                "add",
                "--name",
                name,
                "--colocate",
                "-r",
                "trunk()",
            ])
            .arg(dir),
    )?;
    Ok(())
}

/// Also removes its git worktree.
pub fn forget_workspace(repo: &Path, name: &str) -> Result<()> {
    run_captured(jj(repo).args(["workspace", "forget", name]))?;
    Ok(())
}

pub fn clone(url: &str, dir: &Path) -> Result<()> {
    // `--` keeps a URL starting with `-` from being read as a flag.
    run_captured(
        Command::new("jj")
            .args(["git", "clone", "--colocate", "--", url])
            .arg(dir),
    )?;
    Ok(())
}

/// The first line of each workspace's working-copy description, prefixed with `(empty)` when the
/// change is empty. jj names no workspace when the repo has only one, which gives `None`.
pub fn descriptions(repo: &Path) -> Result<Vec<(Option<String>, String)>> {
    let template = r#"self.working_copies() ++ "\t" ++ if(empty, "(empty) ")
        ++ coalesce(description.first_line(), "(no description set)") ++ "\n""#;
    let output = run_captured(jj(repo).args([
        "log",
        "--ignore-working-copy",
        "--no-graph",
        "--color=never",
        "-r",
        "working_copies()",
        "-T",
        template,
    ]))?;
    Ok(output
        .lines()
        .filter_map(|line| line.split_once('\t'))
        .flat_map(|(names, description)| {
            let names: Vec<_> = names
                .split_whitespace()
                .map(|name| Some(name.trim_end_matches('@').to_owned()))
                .collect();
            let names = if names.is_empty() { vec![None] } else { names };
            names
                .into_iter()
                .map(move |name| (name, description.to_owned()))
        })
        .collect())
}

fn jj(repo: &Path) -> Command {
    let mut command = Command::new("jj");
    command.arg("-R").arg(repo);
    command
}
