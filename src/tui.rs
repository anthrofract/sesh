mod command_tree;
mod terminal;
mod view;

use crate::{
    actions,
    error::UserError,
    project::{Project, Projects},
    session,
};
use anyhow::{Context, Result};
use command_tree::{CommandTree, HelpGroup, Lookup};
use ratatui::{
    crossterm::event::{self, Event, KeyCode, KeyEventKind},
    widgets::ListState,
};
use std::{collections::HashSet, env, iter, path::PathBuf};
use terminal::Terminal;
use view::view;

struct Model {
    roots: Vec<PathBuf>,
    projects: Projects,
    running: HashSet<String>,
    rows: Vec<Row>,
    session: String,
    home: PathBuf,
    cursor: ListState,
    commands: CommandTree,
    pending_keys: Vec<KeyCode>,
    panel: Option<Panel>,
    popup: bool,
    quit: bool,
}

enum Panel {
    Help(Vec<HelpGroup>),
    Output(String),
    Error(String),
}

/// Indices into `Model::projects`; `workspace` is `None` on a project's own line.
#[derive(Clone, Copy)]
struct Row {
    project: usize,
    workspace: Option<usize>,
}

impl Model {
    fn new(roots: Vec<PathBuf>, popup: bool) -> Result<Self> {
        let mut model = Self {
            roots,
            projects: Projects::default(),
            running: HashSet::new(),
            rows: Vec::new(),
            session: String::new(),
            home: env::home_dir().context("could not determine the home directory")?,
            cursor: ListState::default(),
            commands: CommandTree::new(),
            pending_keys: Vec::new(),
            panel: None,
            popup,
            quit: false,
        };
        model.load()?;
        Ok(model)
    }

    /// Keeps the cursor on the selected row, or else the current session's row, or else the first.
    fn load(&mut self) -> Result<()> {
        let selected = self.selected().and_then(|row| self.row_id(row));
        self.projects = Projects::discover(&self.roots)?;
        self.rows = self
            .projects
            .list()
            .iter()
            .enumerate()
            .flat_map(|(project, p)| {
                let workspaces = (0..p.workspaces().len()).map(Some);
                iter::once(None)
                    .chain(workspaces)
                    .map(move |workspace| Row { project, workspace })
            })
            .collect();
        self.running = session::running(&self.projects)?;
        self.session = session::current(&self.projects)?;
        let index = selected
            .and_then(|id| self.position(&id))
            .or_else(|| self.position(&self.session))
            .unwrap_or(0);
        self.cursor.select(Some(index));
        Ok(())
    }

    fn project(&self, p: usize) -> &Project {
        &self.projects.list()[p]
    }

    fn selected(&self) -> Option<Row> {
        self.rows.get(self.cursor.selected()?).copied()
    }

    /// The project's name, or the workspace's id, which never collide.
    fn row_id(&self, row: Row) -> Option<String> {
        let project = self.projects.list().get(row.project)?;
        match row.workspace {
            None => Some(project.name().to_owned()),
            Some(w) => Some(project.workspace_id(project.workspaces().get(w)?)),
        }
    }

    fn position(&self, id: &str) -> Option<usize> {
        self.rows
            .iter()
            .position(|row| self.row_id(*row).as_deref() == Some(id))
    }

    fn after_action(&self) -> Message {
        if self.popup {
            Message::Quit
        } else {
            Message::Refresh
        }
    }
}

#[derive(Clone, Copy)]
enum Message {
    Quit,
    MoveDown,
    MoveUp,
    ShowHelp,
    ClosePanel,
    Refresh,
    Open,
    Delete,
}

pub fn run(roots: Vec<PathBuf>, popup: bool) -> Result<()> {
    let mut model = Model::new(roots, popup)?;
    let mut terminal = Terminal::new()?;
    while !model.quit {
        terminal.draw(|frame| view(&mut model, frame))?;
        let mut next = read_key()?.and_then(|key| message(&mut model, key));
        while let Some(message) = next {
            next = match update(&mut model, message) {
                Ok(next) => next,
                Err(err) => {
                    model.panel = Some(Panel::Error(err.downcast::<UserError>()?.0));
                    None
                }
            };
        }
    }
    Ok(())
}

const NAVIGATION_HELP: [(&str, &str); 5] = [
    ("j/↓", "Move down"),
    ("k/↑", "Move up"),
    ("?", "Show help"),
    ("Esc", "Cancel or close panel"),
    ("q", "Quit"),
];

/// Navigation keys are handled before the command tree, so they always work. Commands from the tree
/// close the panel.
fn message(model: &mut Model, key: KeyCode) -> Option<Message> {
    match key {
        KeyCode::Char('q') => Some(Message::Quit),
        KeyCode::Char('j') | KeyCode::Down => Some(Message::MoveDown),
        KeyCode::Char('k') | KeyCode::Up => Some(Message::MoveUp),
        KeyCode::Char('?') => Some(Message::ShowHelp),
        KeyCode::Esc => Some(Message::ClosePanel),
        _ => {
            model.pending_keys.push(key);
            match model.commands.lookup(&model.pending_keys) {
                Lookup::Command(message) => {
                    model.pending_keys.clear();
                    model.panel = None;
                    Some(message)
                }
                Lookup::Prefix(help) => {
                    model.panel = Some(Panel::Help(help));
                    None
                }
                Lookup::Unbound => {
                    let keys: String = model
                        .pending_keys
                        .drain(..)
                        .map(|key| key.to_string())
                        .collect();
                    model.panel = Some(Panel::Error(format!("Unbound key sequence '{keys}'.")));
                    None
                }
            }
        }
    }
}

/// Returns a follow-up message to handle next, if any.
fn update(model: &mut Model, message: Message) -> Result<Option<Message>> {
    let next = match message {
        Message::Quit => {
            model.quit = true;
            None
        }
        Message::MoveDown => {
            model.cursor.select_next();
            None
        }
        Message::MoveUp => {
            model.cursor.select_previous();
            None
        }
        Message::ShowHelp => {
            model.pending_keys.clear();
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
            model.pending_keys.clear();
            model.panel = None;
            None
        }
        Message::Refresh => {
            model.load()?;
            None
        }
        Message::Open => match model.selected() {
            Some(Row {
                project,
                workspace: Some(workspace),
            }) => {
                let project = model.project(project);
                let workspace = &project.workspaces()[workspace];
                actions::open(project, workspace)?;
                let id = project.workspace_id(workspace);
                model.panel = Some(Panel::Output(format!("Switched to session '{id}'.")));
                Some(model.after_action())
            }
            _ => None,
        },
        Message::Delete => match model.selected() {
            Some(Row {
                project: p,
                workspace: Some(w),
            }) => {
                let project = &mut model.projects.list_mut()[p];
                let workspace = project.workspaces()[w].clone();
                actions::delete(project, &workspace)?;
                let id = project.workspace_id(&workspace);
                let project_row = model
                    .rows
                    .iter()
                    .position(|row| row.project == p && row.workspace.is_none());
                model.cursor.select(project_row);
                model.panel = Some(Panel::Output(format!("Deleted workspace '{id}'.")));
                Some(model.after_action())
            }
            _ => None,
        },
    };
    Ok(next)
}

fn read_key() -> Result<Option<KeyCode>> {
    Ok(match event::read()? {
        Event::Key(key) if key.kind == KeyEventKind::Press => Some(key.code),
        _ => None,
    })
}
