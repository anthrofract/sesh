//! User actions, combining jj workspaces with their tmux sessions.

use crate::{
    project::{DEFAULT_WORKSPACE, Project, Projects},
    session,
};
use anyhow::Result;
use serde::Serialize;
use std::path::PathBuf;

#[derive(Debug, Serialize)]
pub struct WorkspaceInfo {
    pub id: String,
    pub root: PathBuf,
    pub project: String,
    pub project_path: PathBuf,
    pub workspace: String,
    pub path: PathBuf,
    pub running: bool,
}

impl WorkspaceInfo {
    fn new(project: &Project, workspace: &str) -> Result<Self> {
        Ok(Self {
            id: format!("{}/{workspace}", project.name()),
            root: project.root().to_owned(),
            project: project.name().to_owned(),
            project_path: project.path(),
            workspace: workspace.to_owned(),
            path: project.workspace_path(workspace)?,
            running: session::is_running(project, workspace)?,
        })
    }
}

pub fn list(projects: &Projects) -> Result<Vec<WorkspaceInfo>> {
    projects
        .iter()
        .flat_map(|project| {
            project
                .workspaces()
                .map(|workspace| WorkspaceInfo::new(project, workspace))
        })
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
) -> Result<WorkspaceInfo> {
    let project = projects.clone_project(root, url, name)?;
    WorkspaceInfo::new(project, DEFAULT_WORKSPACE)
}
