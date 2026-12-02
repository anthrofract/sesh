mod command_tree;
mod terminal;
mod view;

use crate::{
    actions::{self, WorkspaceInfo},
    project::Projects,
    session,
};
use anyhow::{Context, Result};
use command_tree::CommandTree;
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

#[derive(Clone, Copy)]
enum Message {
    Quit,
    MoveDown,
    MoveUp,
    Open,
}

/// Why the UI stopped.
enum Exit {
    Quit,
    Open { project: String, workspace: String },
}

pub fn run(projects: &Projects) -> Result<()> {
    let mut model = Model::new(projects)?;
    match tui_loop(&mut model)? {
        Exit::Quit => Ok(()),
        Exit::Open { project, workspace } => actions::open(projects, &project, &workspace),
    }
}

fn tui_loop(model: &mut Model) -> Result<Exit> {
    let commands = CommandTree::new();
    let mut terminal = Terminal::new()?;
    loop {
        terminal.draw(|frame| view(model, frame))?;
        if let Some(exit) = read_key()?
            .and_then(|key| message(&commands, key))
            .and_then(|m| update(model, m))
        {
            break Ok(exit);
        }
    }
}

/// Navigation keys are handled before the command tree, so they always work.
fn message(commands: &CommandTree, key: KeyCode) -> Option<Message> {
    match key {
        KeyCode::Char('q') => Some(Message::Quit),
        KeyCode::Char('j') | KeyCode::Down => Some(Message::MoveDown),
        KeyCode::Char('k') | KeyCode::Up => Some(Message::MoveUp),
        _ => commands.message(&[key]),
    }
}

fn update(model: &mut Model, message: Message) -> Option<Exit> {
    match message {
        Message::Quit => Some(Exit::Quit),
        Message::MoveDown => {
            model.list.select_next();
            None
        }
        Message::MoveUp => {
            model.list.select_previous();
            None
        }
        Message::Open => match model
            .list
            .selected()
            .and_then(|index| model.rows.get(index))
        {
            Some(Row::Workspace { project, workspace }) => Some(Exit::Open {
                project: project.clone(),
                workspace: workspace.name.clone(),
            }),
            _ => None,
        },
    }
}

fn read_key() -> Result<Option<KeyCode>> {
    Ok(match event::read()? {
        Event::Key(key) if key.kind == KeyEventKind::Press => Some(key.code),
        _ => None,
    })
}
