mod command_tree;
mod picker;
mod terminal;
mod view;

use crate::{
    actions,
    config::Config,
    error::UserError,
    project::{DEFAULT_WORKSPACE, Project, Projects, repo_name},
    session,
};
use ansi_to_tui::IntoText;
use anyhow::{Context, Result, bail};
use command_tree::{CommandTree, HelpGroup, Lookup};
use picker::{Candidate, Picker};
use ratatui::{
    crossterm::{
        event::{
            self, Event, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind,
        },
        terminal::size,
    },
    layout::{Position, Rect},
    style::Style,
    text::Text,
    widgets::ListState,
};
use ratatui_textarea::{CursorMove, TextArea};
use std::{
    collections::{HashMap, HashSet},
    env, iter,
    path::PathBuf,
};
use terminal::Terminal;
use view::view;

struct Model {
    config: Config,
    projects: Projects,
    running: HashMap<String, Option<String>>,
    rows: Vec<Row>,
    folded: HashSet<String>,
    folded_groups: HashSet<Group>,
    session: String,
    home: PathBuf,
    cursor: ListState,
    list_area: Rect,
    select_after_load: Option<Row>,
    commands: CommandTree,
    pending_keys: Vec<KeyCode>,
    panel: Option<Panel>,
    quit: bool,
    /// `jj log` of the selected row, if it's a workspace.
    log: Option<(Row, Text<'static>)>,
}

enum Panel {
    Help(Vec<HelpGroup>),
    Output(String),
    Error(String),
    Input(Box<Input>),
}

struct Input {
    prompt: String,
    textarea: TextArea<'static>,
    picker: Option<Picker>,
    action: InputAction,
}

enum InputAction {
    NewWorkspace { project: String },
    CloneUrl { named: bool },
    CloneRoot { url: String, named: bool },
    CloneName { url: String, root: String },
    DeleteProject { project: String },
    DeleteSessions { project: String },
    Find { open: bool },
    Start { project: String, workspace: String },
}

impl Input {
    fn new(prompt: String, text: &str, action: InputAction) -> Self {
        let mut textarea = TextArea::new(vec![text.to_owned()]);
        textarea.move_cursor(CursorMove::End);
        textarea.set_cursor_line_style(Style::default());
        Self {
            prompt,
            textarea,
            picker: None,
            action,
        }
    }

    fn picker(prompt: String, candidates: Vec<Candidate>, action: InputAction) -> Self {
        Self {
            picker: Some(Picker::new(candidates)),
            ..Self::new(prompt, "", action)
        }
    }

    /// The selected candidate's value with a picker, otherwise the typed text. `None` if empty.
    fn value(&self) -> Option<String> {
        match &self.picker {
            Some(picker) => picker.selected_value().map(str::to_owned),
            None => Some(self.textarea.lines()[0].trim().to_owned()).filter(|v| !v.is_empty()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Group {
    Active,
    Inactive,
}

#[derive(Clone, PartialEq)]
enum Row {
    Group(Group),
    Project(String),
    Workspace { project: String, workspace: String },
}

impl Model {
    fn new(config: Config) -> Result<Self> {
        let mut model = Self {
            config,
            projects: Projects::default(),
            running: HashMap::new(),
            rows: Vec::new(),
            folded: HashSet::new(),
            folded_groups: HashSet::new(),
            session: String::new(),
            home: env::home_dir().context("could not determine the home directory")?,
            cursor: ListState::default(),
            list_area: Rect::ZERO,
            select_after_load: None,
            commands: CommandTree::new(),
            pending_keys: Vec::new(),
            panel: None,
            quit: false,
            log: None,
        };
        model.load()?;
        Ok(model)
    }

    fn load(&mut self) -> Result<()> {
        let selected = self
            .select_after_load
            .take()
            .or_else(|| self.selected().cloned());
        self.projects = Projects::discover(&self.config.roots)?;
        let sessions = session::sessions(&self.projects)?;
        self.running = sessions.running;
        self.session = sessions.current;
        self.build_rows(selected);
        self.log = None;
        Ok(())
    }

    /// Selects `selected`, unfolding its group and, for a workspace, its project. Otherwise selects
    /// the current session's row, or else the first.
    fn build_rows(&mut self, selected: Option<Row>) {
        let project = match &selected {
            Some(Row::Workspace { project, .. }) => {
                self.folded.remove(project);
                Some(project)
            }
            Some(Row::Project(project)) => Some(project),
            _ => None,
        };
        if let Some(group) = project
            .and_then(|project| self.projects.get(project).ok())
            .map(|project| self.group(project))
        {
            self.folded_groups.remove(&group);
        }
        self.rows = self
            .groups()
            .into_iter()
            .flat_map(|(group, projects)| {
                let rows = if self.folded_groups.contains(&group) {
                    Vec::new()
                } else {
                    projects
                        .into_iter()
                        .flat_map(|project| self.project_rows(project))
                        .collect()
                };
                iter::once(Row::Group(group)).chain(rows)
            })
            .collect();
        let index = selected
            .and_then(|selected| self.rows.iter().position(|row| *row == selected))
            .or_else(|| {
                self.rows.iter().position(|row| {
                    matches!(row, Row::Workspace { project, workspace }
                        if self.project(project).workspace_id(workspace) == self.session)
                })
            })
            .unwrap_or(0);
        self.cursor.select(Some(index));
    }

    fn project_rows(&self, project: &Project) -> Vec<Row> {
        let name = project.name();
        let workspaces = if self.folded.contains(name) {
            &[]
        } else {
            project.workspaces()
        };
        iter::once(Row::Project(name.to_owned()))
            .chain(workspaces.iter().map(|workspace| Row::Workspace {
                project: name.to_owned(),
                workspace: workspace.clone(),
            }))
            .collect()
    }

    fn groups(&self) -> [(Group, Vec<&Project>); 2] {
        let (active, inactive): (Vec<_>, Vec<_>) = self
            .projects
            .list()
            .iter()
            .partition(|project| self.group(project) == Group::Active);
        [(Group::Active, active), (Group::Inactive, inactive)]
    }

    fn group(&self, project: &Project) -> Group {
        let running = project
            .workspaces()
            .iter()
            .any(|workspace| self.running.contains_key(&project.workspace_id(workspace)));
        if running {
            Group::Active
        } else {
            Group::Inactive
        }
    }

    fn project(&self, name: &str) -> &Project {
        self.projects
            .get(name)
            .expect("rows are rebuilt whenever projects change")
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(self.cursor.selected()?)
    }

    /// Runs `jj log` again whenever the selected row changes, and after `load` clears it.
    fn sync_log(&mut self) {
        let selected = self.selected().cloned();
        if self.log.as_ref().map(|(row, _)| row) != selected.as_ref() {
            self.log = selected.map(|row| {
                let text = match &row {
                    Row::Workspace { project, workspace } => {
                        // Enough commits to fill the column, at one or more lines each.
                        let limit = size().map_or(0, |(_, rows)| rows.into());
                        let output = self.project(project).log(workspace, limit);
                        ansi_text(output.unwrap_or_else(|err| format!("{err:#}")))
                    }
                    _ => Text::default(),
                };
                (row, text)
            });
        }
    }
}

fn ansi_text(text: String) -> Text<'static> {
    text.as_bytes()
        .into_text()
        .unwrap_or_else(|_| Text::from(text))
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
    New,
    NewNamed,
    Clone { named: bool },
    SubmitInput,
    Delete,
    DeleteSession,
    Click(Position),
    RightClick(Position),
    ToggleFold,
    Find { open: bool },
    Start { prompt: bool },
}

/// Replays `keys` as key presses before the first draw, such as `o` to find and open a workspace.
pub fn run(config: Config, keys: Option<&str>) -> Result<()> {
    let mut model = Model::new(config)?;
    for key in keys.into_iter().flat_map(str::chars) {
        let next = message(&mut model, KeyEvent::from(KeyCode::Char(key)));
        handle(&mut model, next)?;
    }
    let mut terminal = Terminal::new()?;
    while !model.quit {
        model.sync_log();
        terminal.draw(|frame| view(&mut model, frame))?;
        let next = match event::read()? {
            Event::Key(key) if key.kind == KeyEventKind::Press => message(&mut model, key),
            Event::Mouse(MouseEvent {
                kind, column, row, ..
            }) => {
                let position = Position::new(column, row);
                match kind {
                    MouseEventKind::Down(MouseButton::Left) => Some(Message::Click(position)),
                    MouseEventKind::Down(MouseButton::Right) => Some(Message::RightClick(position)),
                    MouseEventKind::ScrollDown => Some(Message::MoveDown),
                    MouseEventKind::ScrollUp => Some(Message::MoveUp),
                    _ => None,
                }
            }
            _ => None,
        };
        handle(&mut model, next)?;
    }
    Ok(())
}

/// Handles `next` and its follow-ups, showing user errors in the panel.
fn handle(model: &mut Model, mut next: Option<Message>) -> Result<()> {
    while let Some(message) = next {
        next = match update(model, message) {
            Ok(next) => next,
            Err(err) => {
                model.panel = Some(Panel::Error(err.downcast::<UserError>()?.0));
                None
            }
        };
    }
    Ok(())
}

const NAVIGATION_HELP: [(&str, &str); 7] = [
    ("j/↓", "Move down"),
    ("k/↑", "Move up"),
    ("Tab", "Toggle fold"),
    ("/", "Find workspace"),
    ("?", "Show help"),
    ("Esc", "Cancel, or quit"),
    ("q", "Quit"),
];

/// While an input is open, every key goes to it except `Enter`, `Esc`, and the picker's keys.
fn message(model: &mut Model, key: KeyEvent) -> Option<Message> {
    match &mut model.panel {
        Some(Panel::Input(input)) => match (key.code, &mut input.picker) {
            (KeyCode::Enter, _) => Some(Message::SubmitInput),
            (KeyCode::Esc, _) => Some(Message::ClosePanel),
            (KeyCode::Up | KeyCode::Tab, Some(picker)) => {
                picker.select_previous();
                None
            }
            (KeyCode::Down | KeyCode::BackTab, Some(picker)) => {
                picker.select_next();
                None
            }
            (_, picker) => {
                input.textarea.input(key);
                if let Some(picker) = picker {
                    picker.filter(&input.textarea.lines()[0]);
                }
                None
            }
        },
        _ => command_message(model, key.code),
    }
}

/// Navigation keys are handled before the command tree, so they always work. Commands from the tree
/// close the panel.
fn command_message(model: &mut Model, key: KeyCode) -> Option<Message> {
    match key {
        KeyCode::Char('q') => Some(Message::Quit),
        KeyCode::Char('j') | KeyCode::Down => Some(Message::MoveDown),
        KeyCode::Char('k') | KeyCode::Up => Some(Message::MoveUp),
        KeyCode::Tab => Some(Message::ToggleFold),
        KeyCode::Char('/') => Some(Message::Find { open: false }),
        KeyCode::Char('?') => Some(Message::ShowHelp),
        KeyCode::Esc if model.panel.is_none() => Some(Message::Quit),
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
        Message::Click(position) | Message::RightClick(position) => {
            let index = model
                .list_area
                .contains(position)
                .then(|| model.cursor.offset() + usize::from(position.y - model.list_area.y))
                .filter(|index| *index < model.rows.len());
            match index {
                Some(index) => {
                    model.cursor.select(Some(index));
                    matches!(message, Message::RightClick(_)).then_some(Message::ToggleFold)
                }
                None => None,
            }
        }
        Message::ToggleFold => {
            let selected = match model.selected().cloned() {
                Some(Row::Group(group)) => {
                    if !model.folded_groups.remove(&group) {
                        model.folded_groups.insert(group);
                    }
                    Some(Row::Group(group))
                }
                Some(Row::Project(project)) => {
                    if !model.folded.remove(&project) {
                        model.folded.insert(project.clone());
                    }
                    Some(Row::Project(project))
                }
                Some(Row::Workspace { project, .. }) => {
                    model.folded.insert(project.clone());
                    Some(Row::Project(project))
                }
                None => None,
            };
            model.build_rows(selected);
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
        Message::Find { open } => {
            model.pending_keys.clear();
            let candidates = model
                .groups()
                .into_iter()
                .flat_map(|(_, projects)| projects)
                .flat_map(|project| {
                    project.workspaces().iter().map(|workspace| {
                        let id = project.workspace_id(workspace);
                        Candidate {
                            display: id.clone(),
                            value: id,
                        }
                    })
                })
                .collect();
            let prompt = if open {
                "Open workspace"
            } else {
                "Find workspace"
            };
            let input = Input::picker(prompt.to_owned(), candidates, InputAction::Find { open });
            model.panel = Some(Panel::Input(Box::new(input)));
            None
        }
        Message::Refresh => {
            model.load()?;
            None
        }
        Message::Open => match model.selected().cloned() {
            Some(Row::Workspace { project, workspace }) => {
                let project = model.projects.get(&project)?;
                actions::open(project, &workspace, &model.config.windows)?;
                Some(Message::Quit)
            }
            Some(Row::Group(_)) => bail!(invalid_selection()),
            _ => None,
        },
        Message::New => match model.selected().cloned() {
            Some(Row::Project(project) | Row::Workspace { project, .. }) => {
                new_workspace(model, project, None)?
            }
            Some(Row::Group(_)) => bail!(invalid_selection()),
            None => None,
        },
        Message::NewNamed => match model.selected().cloned() {
            Some(Row::Project(project) | Row::Workspace { project, .. }) => {
                let prompt = format!("New in '{project}'");
                let action = InputAction::NewWorkspace { project };
                model.panel = Some(Panel::Input(Box::new(Input::new(prompt, "", action))));
                None
            }
            Some(Row::Group(_)) => bail!(invalid_selection()),
            None => None,
        },
        Message::Clone { named } => {
            let input = Input::new("Clone URL".to_owned(), "", InputAction::CloneUrl { named });
            model.panel = Some(Panel::Input(Box::new(input)));
            None
        }
        Message::Start { prompt } => match model.selected().cloned() {
            Some(Row::Workspace { project, workspace }) if prompt => {
                let id = model.projects.get(&project)?.workspace_id(&workspace);
                let action = InputAction::Start { project, workspace };
                let input = Input::new(format!("Prompt for '{id}'"), "", action);
                model.panel = Some(Panel::Input(Box::new(input)));
                None
            }
            Some(Row::Workspace { project, workspace }) => {
                start_session(model, &project, &workspace, None)?
            }
            Some(_) => bail!(invalid_selection()),
            None => None,
        },
        Message::SubmitInput => match model.panel.take() {
            Some(Panel::Input(input)) => match (input.value(), input.action) {
                (None, _) => None,
                (Some(value), InputAction::NewWorkspace { project }) => {
                    new_workspace(model, project, Some(&value))?
                }
                (Some(url), InputAction::CloneUrl { named }) => {
                    let roots = model.projects.roots().iter().filter_map(|root| {
                        Some(Candidate {
                            display: view::tilde(root, &model.home),
                            value: root.file_name()?.to_str()?.to_owned(),
                        })
                    });
                    let action = InputAction::CloneRoot { url, named };
                    let input = Input::picker("Clone into".to_owned(), roots.collect(), action);
                    model.panel = Some(Panel::Input(Box::new(input)));
                    None
                }
                (Some(root), InputAction::CloneRoot { url, named: false }) => {
                    clone_project(model, &root, &url, None)?
                }
                (Some(root), InputAction::CloneRoot { url, named: true }) => {
                    let name = repo_name(&url).to_owned();
                    let action = InputAction::CloneName { url, root };
                    let input = Input::new("Project name".to_owned(), &name, action);
                    model.panel = Some(Panel::Input(Box::new(input)));
                    None
                }
                (Some(name), InputAction::CloneName { url, root }) => {
                    clone_project(model, &root, &url, Some(&name))?
                }
                (Some(id), InputAction::Find { open }) => {
                    let row = model.projects.list().iter().find_map(|project| {
                        project
                            .workspaces()
                            .iter()
                            .find(|workspace| project.workspace_id(workspace) == id)
                            .map(|workspace| Row::Workspace {
                                project: project.name().to_owned(),
                                workspace: workspace.clone(),
                            })
                    });
                    model.build_rows(row);
                    open.then_some(Message::Open)
                }
                (Some(answer), InputAction::DeleteProject { project }) => {
                    if confirmed(&answer) {
                        actions::delete_project(&mut model.projects, &project)?;
                        model.panel = Some(Panel::Output(format!("Deleted project '{project}'.")));
                        model.select_after_load = model
                            .rows
                            .iter()
                            .find(|row| matches!(row, Row::Project(name) if *name != project))
                            .cloned();
                        Some(Message::Refresh)
                    } else {
                        None
                    }
                }
                (Some(answer), InputAction::DeleteSessions { project }) => {
                    if confirmed(&answer) {
                        let count = actions::delete_sessions(model.projects.get(&project)?)?;
                        let sessions = if count == 1 { "session" } else { "sessions" };
                        model.panel = Some(Panel::Output(format!(
                            "Deleted {count} {sessions} in '{project}'."
                        )));
                        Some(Message::Refresh)
                    } else {
                        None
                    }
                }
                (Some(prompt), InputAction::Start { project, workspace }) => {
                    start_session(model, &project, &workspace, Some(&prompt))?
                }
            },
            _ => None,
        },
        Message::Delete => match model.selected().cloned() {
            Some(Row::Workspace { project, workspace }) => {
                let p = model.projects.get_mut(&project)?;
                let killed = actions::delete_workspace(p, &workspace)?;
                let id = p.workspace_id(&workspace);
                let message = if killed {
                    format!("Deleted workspace and session '{id}'.")
                } else {
                    format!("Deleted workspace '{id}'.")
                };
                model.panel = Some(Panel::Output(message));
                model.select_after_load = Some(Row::Workspace {
                    project,
                    workspace: DEFAULT_WORKSPACE.to_owned(),
                });
                Some(Message::Refresh)
            }
            Some(Row::Project(project)) => {
                let prompt = format!("Completely delete project '{project}' (y/yes)");
                let action = InputAction::DeleteProject { project };
                model.panel = Some(Panel::Input(Box::new(Input::new(prompt, "", action))));
                None
            }
            Some(Row::Group(_)) => bail!(invalid_selection()),
            None => None,
        },
        Message::DeleteSession => match model.selected().cloned() {
            Some(Row::Workspace { project, workspace }) => {
                let project = model.projects.get(&project)?;
                let id = project.workspace_id(&workspace);
                if !actions::delete_session(project, &workspace)? {
                    bail!(UserError(format!("No session for '{id}'.")));
                }
                model.panel = Some(Panel::Output(format!("Deleted session '{id}'.")));
                Some(Message::Refresh)
            }
            Some(Row::Project(project)) => {
                let p = model.projects.get(&project)?;
                let count = p
                    .workspaces()
                    .iter()
                    .filter(|workspace| model.running.contains_key(&p.workspace_id(workspace)))
                    .count();
                if count == 0 {
                    bail!(UserError(format!("No sessions in '{project}'.")));
                }
                let sessions = if count == 1 { "session" } else { "sessions" };
                let prompt = format!("Delete {count} {sessions} in '{project}' (y/yes)");
                let action = InputAction::DeleteSessions { project };
                model.panel = Some(Panel::Input(Box::new(Input::new(prompt, "", action))));
                None
            }
            Some(Row::Group(_)) => bail!(invalid_selection()),
            None => None,
        },
    };
    Ok(next)
}

fn confirmed(answer: &str) -> bool {
    matches!(answer.to_lowercase().as_str(), "y" | "yes")
}

fn invalid_selection() -> UserError {
    UserError("Invalid selection.".to_owned())
}

fn start_session(
    model: &mut Model,
    project: &str,
    workspace: &str,
    prompt: Option<&str>,
) -> Result<Option<Message>> {
    let project = model.projects.get(project)?;
    let workspace = actions::start(project, workspace, &model.config.windows, prompt)?;
    model.panel = Some(Panel::Output(format!(
        "Started session '{}'.",
        workspace.id
    )));
    Ok(Some(Message::Refresh))
}

fn new_workspace(
    model: &mut Model,
    project: String,
    name: Option<&str>,
) -> Result<Option<Message>> {
    let workspace = actions::new_workspace(model.projects.get_mut(&project)?, name)?;
    model.panel = Some(Panel::Output(format!(
        "Created workspace '{}'.",
        workspace.id
    )));
    model.select_after_load = Some(Row::Workspace {
        project,
        workspace: workspace.name,
    });
    Ok(Some(Message::Refresh))
}

fn clone_project(
    model: &mut Model,
    root: &str,
    url: &str,
    name: Option<&str>,
) -> Result<Option<Message>> {
    let project = actions::clone(&mut model.projects, root, url, name)?;
    model.panel = Some(Panel::Output(format!("Cloned project '{}'.", project.name)));
    model.select_after_load = Some(Row::Project(project.name));
    Ok(Some(Message::Refresh))
}
