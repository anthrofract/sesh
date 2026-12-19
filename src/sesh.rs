//! The projects, workspaces and sessions that the CLI and TUI act on.

use crate::{
    command::Runner,
    config::{Config, Pane, Window},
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo_root: Option<PathBuf>,
    pub path: PathBuf,
    pub workspaces: Vec<WorkspaceInfo>,
}

impl ProjectInfo {
    fn new(project: &Project, running: &HashMap<String, Session>) -> Result<Self> {
        Ok(Self {
            name: project.name().to_owned(),
            repo_root: project.repo_root().map(ToOwned::to_owned),
            path: project.path().to_owned(),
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
    config: Config,
    projects: Projects,
}

impl Sesh {
    /// Has no projects until [`Sesh::load`]
    pub fn new(multiplexer: Multiplexer, config: Config) -> Self {
        Self {
            multiplexer,
            config,
            projects: Projects::default(),
        }
    }

    pub fn projects(&self) -> &Projects {
        &self.projects
    }

    pub fn load(&mut self) -> Result<()> {
        self.projects = Projects::discover(&self.config.repo_roots, &self.config.non_repo_dirs)?;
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
        self.multiplexer.sessions(
            &self.projects,
            &self.config.repo_windows,
            self.config.dir_windows(),
        )
    }

    pub fn new_workspace(
        &mut self,
        runner: &Runner,
        project: &str,
        workspace: Option<&str>,
        revision: Option<&str>,
    ) -> Result<WorkspaceInfo> {
        let project = self.projects.get_mut(project)?;
        project.ensure_repo()?;
        let workspace = workspace.map_or_else(|| project.unused_workspace_name(), str::to_owned);
        project.new_workspace(runner, &workspace, revision)?;
        WorkspaceInfo::new(project, &workspace, false)
    }

    pub fn revision_targets(&self, project: &str) -> Result<Vec<String>> {
        self.projects.get(project)?.revision_targets()
    }

    pub fn fetch(&self, runner: &Runner, project: &str) -> Result<()> {
        self.projects.get(project)?.fetch(runner)
    }

    pub fn open(&self, runner: &Runner, project: &str, workspace: &str) -> Result<()> {
        let project = self.projects.get(project)?;
        self.multiplexer
            .open(runner, project, workspace, self.windows(project))
    }

    pub fn start(
        &self,
        runner: &Runner,
        project: &str,
        workspace: &str,
        prompt: Option<&str>,
    ) -> Result<WorkspaceInfo> {
        let project = self.projects.get(project)?;
        let windows = self.windows(project);
        let mut panes = windows.iter().flat_map(|window| &window.panes);
        if prompt.is_some() && !panes.any(Pane::is_agent) {
            bail!(UserError("No agent pane is configured.".to_owned()));
        }
        self.multiplexer
            .start(runner, project, workspace, windows, prompt)?;
        WorkspaceInfo::new(project, workspace, true)
    }

    /// Kills the session last, so deleting the workspace sesh runs in still completes.
    pub fn delete_workspace(
        &mut self,
        runner: &Runner,
        project: &str,
        workspace: &str,
    ) -> Result<()> {
        let project = self.projects.get_mut(project)?;
        project.delete_workspace(runner, workspace)?;
        self.multiplexer.close(runner, project, workspace)?;
        Ok(())
    }

    pub fn delete_project(&mut self, runner: &Runner, project: &str) -> Result<()> {
        let project = self.projects.delete_project(project)?;
        self.multiplexer.close_all(runner, &project)
    }

    pub fn delete_session(&self, runner: &Runner, project: &str, workspace: &str) -> Result<bool> {
        self.multiplexer
            .close(runner, self.projects.get(project)?, workspace)
    }

    pub fn delete_sessions(&self, runner: &Runner, project: &str) -> Result<()> {
        self.multiplexer
            .close_all(runner, self.projects.get(project)?)
    }

    pub fn clone(
        &mut self,
        runner: &Runner,
        repo_root: &str,
        url: &str,
        name: Option<&str>,
    ) -> Result<ProjectInfo> {
        // A freshly cloned project has no sessions yet
        ProjectInfo::new(
            self.projects.clone_project(runner, repo_root, url, name)?,
            &HashMap::new(),
        )
    }

    fn windows(&self, project: &Project) -> &[Window] {
        if project.is_repo() {
            &self.config.repo_windows
        } else {
            self.config.dir_windows()
        }
    }
}
