//! User actions, combining jj workspaces with their tmux sessions.

use crate::{
    project::{Project, Projects},
    session,
};
use anyhow::Result;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct ProjectInfo {
    pub name: String,
    pub root: PathBuf,
    pub path: PathBuf,
    pub workspaces: Vec<WorkspaceInfo>,
}

impl ProjectInfo {
    fn new(project: &Project) -> Result<Self> {
        Ok(Self {
            name: project.name().to_owned(),
            root: project.root().to_owned(),
            path: project.path(),
            workspaces: project
                .workspaces()
                .map(|workspace| WorkspaceInfo::new(project, workspace))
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
    fn new(project: &Project, workspace: &str) -> Result<Self> {
        Ok(Self {
            id: format!("{}/{workspace}", project.name()),
            name: workspace.to_owned(),
            path: project.workspace_path(workspace)?,
            running: session::is_running(project, workspace)?,
        })
    }
}

pub fn list(projects: &Projects) -> Result<Vec<ProjectInfo>> {
    projects.iter().map(ProjectInfo::new).collect()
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
    WorkspaceInfo::new(project, &workspace)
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
    ProjectInfo::new(projects.clone_project(root, url, name)?)
}
