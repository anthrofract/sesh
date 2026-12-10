//! The projects, workspaces and sessions that the CLI and TUI act on.

use crate::{
    config::{Pane, Window},
    error::UserError,
    multiplexer::{Multiplexer, Session, Sessions},
    project::{Project, Projects},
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
                .sorted_workspaces()
                .into_iter()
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

pub struct Sesh {
    multiplexer: Multiplexer,
    roots: Vec<PathBuf>,
    window_layout: Vec<Window>,
    projects: Projects,
}

impl Sesh {
    /// Has no projects until [`Sesh::load`]
    pub fn new(multiplexer: Multiplexer, roots: Vec<PathBuf>, window_layout: Vec<Window>) -> Self {
        Self {
            multiplexer,
            roots,
            window_layout,
            projects: Projects::default(),
        }
    }

    pub fn projects(&self) -> &Projects {
        &self.projects
    }

    pub fn load(&mut self) -> Result<()> {
        self.projects = Projects::discover(&self.roots)?;
        Ok(())
    }

    /// Projects by path, each with its workspaces in [`Project::sorted_workspaces`] order
    pub fn list(&self) -> Result<Vec<ProjectInfo>> {
        let running = self.sessions()?.running;
        let mut projects = self
            .projects
            .list()
            .iter()
            .map(|project| ProjectInfo::new(project, &running))
            .collect::<Result<Vec<_>>>()?;
        projects.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(projects)
    }

    pub fn sessions(&self) -> Result<Sessions> {
        self.multiplexer
            .sessions(&self.projects, &self.window_layout)
    }

    pub fn new_workspace(
        &mut self,
        project: &str,
        workspace: Option<&str>,
        revision: Option<&str>,
    ) -> Result<WorkspaceInfo> {
        let project = self.projects.get_mut(project)?;
        let workspace = workspace.map_or_else(|| project.unused_workspace_name(), str::to_owned);
        project.new_workspace(&workspace, revision)?;
        WorkspaceInfo::new(project, &workspace, false)
    }

    pub fn revision_targets(&self, project: &str) -> Result<Vec<String>> {
        self.projects.get(project)?.revision_targets()
    }

    pub fn open(&self, project: &str, workspace: &str) -> Result<()> {
        self.multiplexer
            .open(self.projects.get(project)?, workspace, &self.window_layout)
    }

    pub fn start(
        &self,
        project: &str,
        workspace: &str,
        prompt: Option<&str>,
    ) -> Result<WorkspaceInfo> {
        let mut panes = self.window_layout.iter().flat_map(|window| &window.panes);
        if prompt.is_some() && !panes.any(Pane::is_agent) {
            bail!(UserError("No agent pane is configured.".to_owned()));
        }
        let project = self.projects.get(project)?;
        self.multiplexer
            .start(project, workspace, &self.window_layout, prompt)?;
        WorkspaceInfo::new(project, workspace, true)
    }

    /// Kills the session last, so deleting the workspace sesh runs in still completes.
    pub fn delete_workspace(&mut self, project: &str, workspace: &str) -> Result<bool> {
        let project = self.projects.get_mut(project)?;
        project.delete_workspace(workspace)?;
        self.multiplexer.close(project, workspace)
    }

    pub fn delete_project(&mut self, project: &str) -> Result<()> {
        let project = self.projects.delete_project(project)?;
        self.multiplexer.close_all(&project)?;
        Ok(())
    }

    pub fn delete_session(&self, project: &str, workspace: &str) -> Result<bool> {
        self.multiplexer
            .close(self.projects.get(project)?, workspace)
    }

    pub fn delete_sessions(&self, project: &str) -> Result<usize> {
        self.multiplexer.close_all(self.projects.get(project)?)
    }

    pub fn clone(&mut self, root: &str, url: &str, name: Option<&str>) -> Result<ProjectInfo> {
        // A freshly cloned project has no sessions yet
        ProjectInfo::new(
            self.projects.clone_project(root, url, name)?,
            &HashMap::new(),
        )
    }
}
