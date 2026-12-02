mod command_tree;
mod terminal;
mod view;

use crate::{
    actions::{self, WorkspaceInfo},
    project::Projects,
    session,
};
use anyhow::{Context, Result};
use command_tree::{CommandTree, HelpGroup};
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
    commands: CommandTree,
    panel: Option<Panel>,
    popup: bool,
    quit: bool,
}

enum Panel {
    Help(Vec<HelpGroup>),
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
    fn new(projects: &Projects, popup: bool) -> Result<Self> {
        let mut model = Self {
            rows: Vec::new(),
            session: String::new(),
            home: env::home_dir().context("could not determine the home directory")?,
            list: ListState::default(),
            commands: CommandTree::new(),
            panel: None,
            popup,
            quit: false,
        };
        model.refresh(projects)?;
        let current = model
            .rows
            .iter()
            .position(
                |row| matches!(row, Row::Workspace { workspace, .. } if workspace.id == model.session),
            )
            .unwrap_or(0);
        model.list.select(Some(current));
        Ok(model)
    }

    fn refresh(&mut self, projects: &Projects) -> Result<()> {
        self.rows = load_rows(projects)?;
        self.session = session::current(projects)?;
        Ok(())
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
    ShowHelp,
    ClosePanel,
    Open,
}

pub fn run(projects: &Projects, popup: bool) -> Result<()> {
    let mut model = Model::new(projects, popup)?;
    let mut terminal = Terminal::new()?;
    while !model.quit {
        terminal.draw(|frame| view(&mut model, frame))?;
        let mut next = read_key()?.and_then(|key| message(&model.commands, key));
        while let Some(message) = next {
            next = update(&mut model, projects, message)?;
        }
    }
    Ok(())
}

const NAVIGATION_HELP: [(&str, &str); 5] = [
    ("j/↓", "Move down"),
    ("k/↑", "Move up"),
    ("?", "Show help"),
    ("Esc", "Close panel"),
    ("q", "Quit"),
];

/// Navigation keys are handled before the command tree, so they always work.
fn message(commands: &CommandTree, key: KeyCode) -> Option<Message> {
    match key {
        KeyCode::Char('q') => Some(Message::Quit),
        KeyCode::Char('j') | KeyCode::Down => Some(Message::MoveDown),
        KeyCode::Char('k') | KeyCode::Up => Some(Message::MoveUp),
        KeyCode::Char('?') => Some(Message::ShowHelp),
        KeyCode::Esc => Some(Message::ClosePanel),
        _ => commands.message(&[key]),
    }
}

/// Returns a follow-up message to handle next, if any.
fn update(model: &mut Model, projects: &Projects, message: Message) -> Result<Option<Message>> {
    let next = match message {
        Message::Quit => {
            model.quit = true;
            None
        }
        Message::MoveDown => {
            model.list.select_next();
            None
        }
        Message::MoveUp => {
            model.list.select_previous();
            None
        }
        Message::ShowHelp => {
            let navigation = HelpGroup {
                title: "Navigation".to_owned(),
                entries: NAVIGATION_HELP
                    .iter()
                    .map(|(key, description)| ((*key).to_owned(), (*description).to_owned()))
                    .collect(),
            };
            let mut groups = model.commands.help().to_vec();
            groups.push(navigation);
            model.panel = Some(Panel::Help(groups));
            None
        }
        Message::ClosePanel => {
            model.panel = None;
            None
        }
        Message::Open => {
            let selected = match model
                .list
                .selected()
                .and_then(|index| model.rows.get(index))
            {
                Some(Row::Workspace { project, workspace }) => {
                    Some((project.clone(), workspace.name.clone()))
                }
                _ => None,
            };
            match selected {
                Some((project, workspace)) => {
                    actions::open(projects, &project, &workspace)?;
                    if model.popup {
                        Some(Message::Quit)
                    } else {
                        model.refresh(projects)?;
                        None
                    }
                }
                None => None,
            }
        }
    };
    Ok(next)
}

fn read_key() -> Result<Option<KeyCode>> {
    Ok(match event::read()? {
        Event::Key(key) if key.kind == KeyEventKind::Press => Some(key.code),
        _ => None,
    })
}
