//! User actions, combining jj workspaces with their tmux sessions.

use crate::{
    config::{Pane, Window},
    error::UserError,
    project::{Project, Projects},
    session::{self, Session},
};
use anyhow::{Result, bail};
use serde::Serialize;
use std::{collections::HashMap, path::PathBuf};

#[derive(Debug, Serialize)]
pub struct ProjectInfo {
    pub name: String,
    pub root: PathBuf,
    pub path: PathBuf,
    pub workspaces: Vec<WorkspaceInfo>,
}

impl ProjectInfo {
    fn new(project: &Project, running: &HashMap<String, Session>) -> Result<Self> {
        Ok(Self {
            name: project.name().to_owned(),
            root: project.root().to_owned(),
            path: project.path(),
            workspaces: project
                .workspaces()
                .iter()
                .map(|workspace| {
                    let id = project.workspace_id(workspace);
                    WorkspaceInfo::new(project, workspace, running.contains_key(&id))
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
    let running = session::sessions(projects)?.running;
    projects
        .list()
        .iter()
        .map(|project| ProjectInfo::new(project, &running))
        .collect()
}

pub fn new_workspace(project: &mut Project, workspace: Option<&str>) -> Result<WorkspaceInfo> {
    let workspace = workspace.map_or_else(|| project.unused_workspace_name(), str::to_owned);
    project.new_workspace(&workspace)?;
    WorkspaceInfo::new(project, &workspace, false)
}

pub fn open(project: &Project, workspace: &str, windows: &[Window]) -> Result<()> {
    session::open(project, workspace, windows)
}

pub fn start(
    project: &Project,
    workspace: &str,
    windows: &[Window],
    prompt: Option<&str>,
) -> Result<WorkspaceInfo> {
    let mut panes = windows.iter().flat_map(|window| &window.panes);
    if prompt.is_some() && !panes.any(|pane| matches!(pane, Pane::Agent { .. })) {
        bail!(UserError("No agent pane is configured.".to_owned()));
    }
    session::start(project, workspace, windows, prompt)?;
    WorkspaceInfo::new(project, workspace, true)
}

/// Kills the session last, so deleting the workspace sesh runs in still completes.
pub fn delete_workspace(project: &mut Project, workspace: &str) -> Result<bool> {
    project.delete_workspace(workspace)?;
    session::close(project, workspace)
}

pub fn delete_project(projects: &mut Projects, project: &str) -> Result<()> {
    let project = projects.delete_project(project)?;
    session::close_all(&project)?;
    Ok(())
}

pub fn delete_session(project: &Project, workspace: &str) -> Result<bool> {
    session::close(project, workspace)
}

pub fn delete_sessions(project: &Project) -> Result<usize> {
    session::close_all(project)
}

pub fn clone(
    projects: &mut Projects,
    root: &str,
    url: &str,
    name: Option<&str>,
) -> Result<ProjectInfo> {
    // A freshly cloned project has no sessions yet.
    ProjectInfo::new(projects.clone_project(root, url, name)?, &HashMap::new())
}
