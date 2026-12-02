//! User actions, combining jj workspaces with their tmux sessions.

use crate::{
    project::{Project, Projects},
    session,
};
use anyhow::Result;
use serde::Serialize;
use std::{collections::HashSet, path::PathBuf};

#[derive(Debug, Serialize)]
pub struct ProjectInfo {
    pub name: String,
    pub root: PathBuf,
    pub path: PathBuf,
    pub workspaces: Vec<WorkspaceInfo>,
}

impl ProjectInfo {
    fn new(project: &Project, running: &HashSet<String>) -> Result<Self> {
        Ok(Self {
            name: project.name().to_owned(),
            root: project.root().to_owned(),
            path: project.path(),
            workspaces: project
                .workspaces()
                .iter()
                .map(|workspace| {
                    let id = project.workspace_id(workspace);
                    WorkspaceInfo::new(project, workspace, running.contains(&id))
                })
                .collect::<Result<_>>()?,
        })
    }
}

#[derive(Debug, Serialize)]
pub struct WorkspaceInfo {
    pub id: String,
    pub name: String,
    pub path: PathBuf,
    pub running: bool,
}

impl WorkspaceInfo {
    fn new(project: &Project, workspace: &str, running: bool) -> Result<Self> {
        Ok(Self {
            id: project.workspace_id(workspace),
            name: workspace.to_owned(),
            path: project.workspace_path(workspace)?,
            running,
        })
    }
}

pub fn list(projects: &Projects) -> Result<Vec<ProjectInfo>> {
    let running = session::running(projects)?;
    projects
        .list()
        .iter()
        .map(|project| ProjectInfo::new(project, &running))
        .collect()
}

pub fn create(
    projects: &mut Projects,
    project: &str,
    workspace: Option<&str>,
) -> Result<WorkspaceInfo> {
    let project = projects.get_mut(project)?;
    let workspace = workspace.map_or_else(|| project.unused_workspace_name(), str::to_owned);
    project.add_workspace(&workspace)?;
    session::open(project, &workspace)?;
    WorkspaceInfo::new(project, &workspace, true)
}

pub fn open(projects: &Projects, project: &str, workspace: &str) -> Result<()> {
    session::open(projects.get(project)?, workspace)
}

/// Kills the session last, so removing the session sesh runs in still completes.
pub fn remove(projects: &mut Projects, project: &str, workspace: &str) -> Result<()> {
    let project = projects.get_mut(project)?;
    project.remove_workspace(workspace)?;
    session::close(project, workspace)
}

pub fn clone(
    projects: &mut Projects,
    root: &str,
    url: &str,
    name: Option<&str>,
) -> Result<ProjectInfo> {
    // A freshly cloned project has no sessions yet.
    ProjectInfo::new(projects.clone_project(root, url, name)?, &HashSet::new())
}
