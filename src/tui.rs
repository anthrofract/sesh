mod terminal;
mod view;

use crate::{
    actions::{self, WorkspaceInfo},
    project::Projects,
    session,
};
use anyhow::{Context, Result};
use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyEventKind},
    widgets::ListState,
};
use std::{env, path::PathBuf};
use terminal::Terminal;
use view::view;

struct Model {
    rows: Vec<Row>,
    session: String,
    home: PathBuf,
    list: ListState,
}

enum Row {
    Project {
        path: PathBuf,
    },
    Workspace {
        project: String,
        workspace: WorkspaceInfo,
    },
}

impl Model {
    fn new(projects: &Projects) -> Result<Self> {
        let rows = load_rows(projects)?;
        let session = session::current(projects)?;
        let current = rows
            .iter()
            .position(
                |row| matches!(row, Row::Workspace { workspace, .. } if workspace.id == session),
            )
            .unwrap_or(0);
        Ok(Self {
            rows,
            session,
            home: env::home_dir().context("could not determine the home directory")?,
            list: ListState::default().with_selected(Some(current)),
        })
    }
}

fn load_rows(projects: &Projects) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for project in actions::list(projects)? {
        rows.push(Row::Project { path: project.path });
        rows.extend(
            project
                .workspaces
                .into_iter()
                .map(|workspace| Row::Workspace {
                    project: project.name.clone(),
                    workspace,
                }),
        );
    }
    Ok(rows)
}

pub fn run(projects: &Projects) -> Result<()> {
    let mut model = Model::new(projects)?;
    if let Some((project, workspace)) = tui_loop(&mut model)? {
        actions::open(projects, &project, &workspace)?;
    }
    Ok(())
}

/// Returns the project and name of the workspace picked with enter, or `None` on quit.
fn tui_loop(model: &mut Model) -> Result<Option<(String, String)>> {
    let mut terminal = Terminal::new()?;
    loop {
        terminal.draw(|frame| view(model, frame))?;
        match read_key()? {
            Some(KeyCode::Char('q')) => break Ok(None),
            Some(KeyCode::Char('j') | KeyCode::Down) => model.list.select_next(),
            Some(KeyCode::Char('k') | KeyCode::Up) => model.list.select_previous(),
            Some(KeyCode::Enter) => {
                if let Some(Row::Workspace { project, workspace }) = model
                    .list
                    .selected()
                    .and_then(|index| model.rows.get(index))
                {
                    break Ok(Some((project.clone(), workspace.name.clone())));
                }
            }
            _ => {}
        }
    }
}

fn read_key() -> Result<Option<KeyCode>> {
    Ok(match event::read()? {
        Event::Key(key) if key.kind == KeyEventKind::Press => Some(key.code),
        _ => None,
    })
}
