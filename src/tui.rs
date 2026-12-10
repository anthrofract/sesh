mod command_tree;
mod picker;
mod terminal;
mod view;

use crate::{
    error::UserError,
    multiplexer::Session,
    project::{DEFAULT_WORKSPACE, Project, repo_name},
    sesh::Sesh,
};
use anyhow::{Context, Result, bail};
use command_tree::{CommandTree, HelpGroup, Lookup};
use picker::{Candidate, Picker};
use ratatui::{
    crossterm::event::{
        self, Event, KeyCode, KeyEvent, KeyEventKind, MouseButton, MouseEvent, MouseEventKind,
    },
    layout::{Position, Rect},
    style::Color,
    widgets::ListState,
};
use ratatui_textarea::{CursorMove, TextArea};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    env, iter,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
use terminal::Terminal;
use terminal_colorsaurus::ColorPalette;
use view::{selection_color, view};

struct Model {
    sesh: Sesh,
    running: HashMap<String, Session>,
    last_operations: HashMap<String, SystemTime>,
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
    selection_color: Color,
    last_refresh: Instant,
    quit: bool,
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
    on_submit: OnSubmit,
}

/// Acts on an input's submitted value, returning a follow-up message, if any.
type OnSubmit = Box<dyn FnOnce(&mut Model, String) -> Result<Option<Message>>>;

impl Input {
    fn new(
        prompt: String,
        text: &str,
        on_submit: impl FnOnce(&mut Model, String) -> Result<Option<Message>> + 'static,
    ) -> Self {
        let mut textarea = TextArea::new(vec![text.to_owned()]);
        textarea.move_cursor(CursorMove::End);
        Self {
            prompt,
            textarea,
            picker: None,
            on_submit: Box::new(on_submit),
        }
    }

    fn picker(
        prompt: String,
        candidates: Vec<Candidate>,
        on_submit: impl FnOnce(&mut Model, String) -> Result<Option<Message>> + 'static,
    ) -> Self {
        Self {
            picker: Some(Picker::new(candidates)),
            ..Self::new(prompt, "", on_submit)
        }
    }

    /// The selected candidate's value with a picker, otherwise the typed text. `None` if empty.
    fn value(&self) -> Option<String> {
        match &self.picker {
            Some(picker) => picker.selected_value().map(str::to_owned),
            None => Some(self.textarea.lines()[0].trim().to_owned()).filter(|v| !v.is_empty()),
        }
    }

    fn filter_picker(&mut self) {
        if let Some(picker) = &mut self.picker {
            picker.filter(&self.textarea.lines()[0]);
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
    fn new(sesh: Sesh, color_palette: Option<ColorPalette>) -> Result<Self> {
        let mut model = Self {
            sesh,
            running: HashMap::new(),
            last_operations: HashMap::new(),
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
            selection_color: selection_color(color_palette.as_ref()),
            last_refresh: Instant::now(),
            quit: false,
        };
        model.load()?;
        Ok(model)
    }

    fn load(&mut self) -> Result<()> {
        self.sesh.load()?;
        let selected = self
            .select_after_load
            .take()
            .or_else(|| self.selected().cloned());
        let sessions = self.sesh.sessions()?;
        self.running = sessions.running;
        self.session = sessions.current;
        self.last_operations = self
            .sesh
            .projects()
            .list()
            .iter()
            .filter_map(|project| Some((project.name().to_owned(), project.last_operation()?)))
            .collect();
        self.build_rows(selected);
        self.last_refresh = Instant::now();
        Ok(())
    }

    fn can_auto_refresh(&self) -> bool {
        !matches!(self.panel, Some(Panel::Input(_))) && self.pending_keys.is_empty()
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
            .and_then(|project| self.sesh.projects().get(project).ok())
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
            Vec::new()
        } else {
            project.sorted_workspaces()
        };
        iter::once(Row::Project(name.to_owned()))
            .chain(workspaces.into_iter().map(|workspace| Row::Workspace {
                project: name.to_owned(),
                workspace: workspace.to_owned(),
            }))
            .collect()
    }

    /// Each group's projects, most recently attached first, then most recent jj operation, then
    /// by path
    fn groups(&self) -> [(Group, Vec<&Project>); 2] {
        let (mut active, mut inactive): (Vec<_>, Vec<_>) = self
            .sesh
            .projects()
            .list()
            .iter()
            .partition(|project| self.group(project) == Group::Active);
        for projects in [&mut active, &mut inactive] {
            projects.sort_by_cached_key(|project| {
                (
                    Reverse((
                        self.last_attached(project),
                        self.last_operations.get(project.name()),
                    )),
                    project.path(),
                )
            });
        }
        [(Group::Active, active), (Group::Inactive, inactive)]
    }

    fn last_attached(&self, project: &Project) -> Option<u64> {
        project
            .workspaces()
            .iter()
            .filter_map(|workspace| self.running.get(&project.workspace_id(workspace)))
            .map(|session| session.last_attached)
            .max()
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
        self.sesh
            .projects()
            .get(name)
            .expect("rows are rebuilt whenever projects change")
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(self.cursor.selected()?)
    }

    /// The selected row's project, for commands on a project or any of its workspaces.
    fn selected_project(&self) -> Result<String> {
        match self.selected() {
            Some(Row::Project(project) | Row::Workspace { project, .. }) => Ok(project.clone()),
            _ => bail!(invalid_selection()),
        }
    }

    fn selected_workspace(&self) -> Result<(String, String)> {
        match self.selected() {
            Some(Row::Workspace { project, workspace }) => Ok((project.clone(), workspace.clone())),
            _ => bail!(invalid_selection()),
        }
    }

    /// The row of the workspace with session name `id`.
    fn workspace_row(&self, id: &str) -> Option<Row> {
        self.sesh.projects().list().iter().find_map(|project| {
            project
                .workspaces()
                .iter()
                .find(|workspace| project.workspace_id(workspace) == id)
                .map(|workspace| Row::Workspace {
                    project: project.name().to_owned(),
                    workspace: workspace.clone(),
                })
        })
    }

    fn ask(&mut self, input: Input) {
        self.panel = Some(Panel::Input(Box::new(input)));
    }

    /// Pastes into the open input, joining lines with spaces since the input holds 1 line
    fn paste(&mut self, text: &str) {
        if let Some(Panel::Input(input)) = &mut self.panel {
            let lines: Vec<_> = text
                .split(['\r', '\n'])
                .filter(|line| !line.is_empty())
                .collect();
            input.textarea.insert_str(lines.join(" "));
            input.filter_picker();
        }
    }

    /// Shows `message`, then reloads, selecting `select` if given.
    fn done(&mut self, message: String, select: Option<Row>) -> Option<Message> {
        self.panel = Some(Panel::Output(message));
        self.select_after_load = select;
        Some(Message::Refresh)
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
    New { named: bool, on_target: bool },
    Clone { named: bool },
    Fetch,
    SubmitInput,
    Delete,
    DeleteSession,
    Click(Position),
    RightClick(Position),
    ToggleFold,
    Find { open: bool, active: bool },
    Start,
    StartWithPrompt,
}

/// Replays `keys` as key presses before the first draw, such as `O` to find and open a workspace.
pub fn run(sesh: Sesh, keys: Option<&str>, refresh_interval: Option<Duration>) -> Result<()> {
    let mut terminal = Terminal::new()?;
    let mut model = Model::new(sesh, terminal.query_color_palette())?;
    // Run in the home dir, so deleting a workspace can't remove the cwd
    env::set_current_dir(&model.home).context("could not change to the home directory")?;
    for key in keys.into_iter().flat_map(str::chars) {
        let next = message(&mut model, KeyEvent::from(KeyCode::Char(key)));
        handle(&mut model, next)?;
    }
    while !model.quit {
        terminal.draw(|frame| view(&mut model, frame))?;
        let next = next_message(&mut model, refresh_interval)?;
        handle(&mut model, next)?;
    }
    Ok(())
}

fn next_message(model: &mut Model, refresh_interval: Option<Duration>) -> Result<Option<Message>> {
    if let Some(interval) = refresh_interval
        && model.can_auto_refresh()
    {
        let timeout = interval.saturating_sub(model.last_refresh.elapsed());
        if !event::poll(timeout)? {
            return Ok(Some(Message::Refresh));
        }
    }
    Ok(match event::read()? {
        Event::Key(key) if key.kind == KeyEventKind::Press => message(model, key),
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
        Event::Paste(text) => {
            model.paste(&text);
            None
        }
        _ => None,
    })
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

const NAVIGATION_HELP: [(&str, &str); 8] = [
    ("?", "Show help"),
    ("j/↓", "Move down"),
    ("k/↑", "Move up"),
    ("Tab", "Toggle fold"),
    ("Bksp", "Refresh"),
    ("/", "Find workspace"),
    ("q", "Quit"),
    ("Esc", "Cancel or quit"),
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
            _ => {
                input.textarea.input(key);
                input.filter_picker();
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
        KeyCode::Backspace => Some(Message::Refresh),
        KeyCode::Char('/') => Some(Message::Find {
            open: false,
            active: false,
        }),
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
    match message {
        Message::Quit => model.quit = true,
        Message::MoveDown => model.cursor.select_next(),
        Message::MoveUp => model.cursor.select_previous(),
        Message::Click(position) => return Ok(click(model, position, false)),
        Message::RightClick(position) => return Ok(click(model, position, true)),
        Message::ToggleFold => toggle_fold(model),
        Message::ShowHelp => show_help(model),
        Message::ClosePanel => {
            model.pending_keys.clear();
            model.panel = None;
        }
        Message::Find { open, active } => find(model, open, active),
        Message::Refresh => model.load()?,
        Message::Open => return open(model),
        Message::New { named, on_target } => {
            let project = model.selected_project()?;
            model.project(&project).ensure_repo()?;
            match (named, on_target) {
                (false, false) => return new_workspace(model, project, None, None),
                (false, true) => ask_new_target(model, project, None)?,
                (true, _) => ask_new_name(model, project, on_target),
            }
        }
        Message::Clone { named } => ask_clone_url(model, named),
        Message::Fetch => return fetch(model),
        Message::Start => {
            let (project, workspace) = model.selected_workspace()?;
            return start_session(model, project, workspace, None);
        }
        Message::StartWithPrompt => {
            let (project, workspace) = model.selected_workspace()?;
            let id = model.project(&project).workspace_id(&workspace);
            model.ask(Input::new(
                format!("Prompt for '{id}'"),
                "",
                move |model, prompt| start_session(model, project, workspace, Some(&prompt)),
            ));
        }
        Message::SubmitInput => {
            if let Some(Panel::Input(input)) = model.panel.take()
                && let Some(value) = input.value()
            {
                return (input.on_submit)(model, value);
            }
        }
        Message::Delete => return delete(model),
        Message::DeleteSession => return delete_session(model),
    }
    Ok(None)
}

/// Selects the clicked row, and toggles its fold if `toggle`.
fn click(model: &mut Model, position: Position, toggle: bool) -> Option<Message> {
    let index = model
        .list_area
        .contains(position)
        .then(|| model.cursor.offset() + usize::from(position.y - model.list_area.y))
        .filter(|index| *index < model.rows.len())?;
    model.cursor.select(Some(index));
    toggle.then_some(Message::ToggleFold)
}

/// Folds or unfolds the selected group or project. On a workspace, folds its project.
fn toggle_fold(model: &mut Model) {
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
}

fn show_help(model: &mut Model) {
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
}

/// Asks for a workspace in a picker, then selects it, and opens it if `open`. Only offers
/// workspaces with a session if `active`.
fn find(model: &mut Model, open: bool, active: bool) {
    model.pending_keys.clear();
    let candidates = model
        .groups()
        .into_iter()
        .flat_map(|(_, projects)| projects)
        .flat_map(|project| {
            project
                .sorted_workspaces()
                .into_iter()
                .filter_map(|workspace| {
                    let id = project.workspace_id(workspace);
                    let session = model.running.get(&id);
                    if active && session.is_none() {
                        return None;
                    }
                    Some(Candidate {
                        display: id.clone(),
                        value: id,
                        detail: session.and_then(|session| session.title.clone()),
                    })
                })
        })
        .collect();
    let prompt = match (open, active) {
        (true, true) => "Open active workspace",
        (true, false) => "Open workspace",
        (false, _) => "Find workspace",
    };
    model.ask(Input::picker(
        prompt.to_owned(),
        candidates,
        move |model, id| {
            let row = model.workspace_row(&id);
            model.build_rows(row);
            Ok(open.then_some(Message::Open))
        },
    ));
}

/// Opens the selected workspace's session and quits. Does nothing on a project.
fn open(model: &mut Model) -> Result<Option<Message>> {
    match model.selected() {
        Some(Row::Workspace { project, workspace }) => {
            model.sesh.open(project, workspace)?;
            Ok(Some(Message::Quit))
        }
        Some(Row::Project(_)) => Ok(None),
        _ => bail!(invalid_selection()),
    }
}

/// Deletes the selected workspace, or asks to confirm deleting the selected project.
fn delete(model: &mut Model) -> Result<Option<Message>> {
    match model.selected().cloned() {
        Some(Row::Workspace { project, workspace }) => {
            let id = model.project(&project).workspace_id(&workspace);
            let killed = model.sesh.delete_workspace(&project, &workspace)?;
            let message = if killed {
                format!("Deleted workspace and session '{id}'.")
            } else {
                format!("Deleted workspace '{id}'.")
            };
            let default = Row::Workspace {
                project,
                workspace: DEFAULT_WORKSPACE.to_owned(),
            };
            Ok(model.done(message, Some(default)))
        }
        Some(Row::Project(project)) => {
            model.project(&project).ensure_repo()?;
            let prompt = format!("Completely delete project '{project}' (y/yes)");
            model.ask(Input::new(prompt, "", move |model, answer| {
                if !confirmed(&answer) {
                    return Ok(None);
                }
                model.sesh.delete_project(&project)?;
                let select = model
                    .rows
                    .iter()
                    .find(|row| matches!(row, Row::Project(name) if *name != project))
                    .cloned();
                Ok(model.done(format!("Deleted project '{project}'."), select))
            }));
            Ok(None)
        }
        _ => bail!(invalid_selection()),
    }
}

/// Kills the selected workspace's session, or asks to confirm killing all of a project's.
fn delete_session(model: &mut Model) -> Result<Option<Message>> {
    match model.selected().cloned() {
        Some(Row::Workspace { project, workspace }) => {
            let id = model.project(&project).workspace_id(&workspace);
            if !model.sesh.delete_session(&project, &workspace)? {
                bail!(UserError(format!("No session for '{id}'.")));
            }
            Ok(model.done(format!("Deleted session '{id}'."), None))
        }
        Some(Row::Project(project)) => {
            let p = model.project(&project);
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
            model.ask(Input::new(prompt, "", move |model, answer| {
                if !confirmed(&answer) {
                    return Ok(None);
                }
                let count = model.sesh.delete_sessions(&project)?;
                let sessions = if count == 1 { "session" } else { "sessions" };
                let message = format!("Deleted {count} {sessions} in '{project}'.");
                Ok(model.done(message, None))
            }));
            Ok(None)
        }
        _ => bail!(invalid_selection()),
    }
}

/// Asks for the URL to clone, then the repo root to clone into, then the project name if `named`.
fn ask_clone_url(model: &mut Model, named: bool) {
    model.ask(Input::new("Clone URL".to_owned(), "", move |model, url| {
        ask_clone_repo_root(model, url, named);
        Ok(None)
    }));
}

fn ask_clone_repo_root(model: &mut Model, url: String, named: bool) {
    let repo_roots = model
        .sesh
        .projects()
        .repo_roots()
        .iter()
        .filter_map(|root| {
            Some(Candidate {
                display: view::tilde(root, &model.home),
                value: root.file_name()?.to_str()?.to_owned(),
                detail: None,
            })
        });
    model.ask(Input::picker(
        "Clone into".to_owned(),
        repo_roots.collect(),
        move |model, repo_root| {
            if !named {
                return clone_project(model, &repo_root, &url, None);
            }
            let name = repo_name(&url).to_owned();
            model.ask(Input::new(
                "Project name".to_owned(),
                &name,
                move |model, name| clone_project(model, &repo_root, &url, Some(&name)),
            ));
            Ok(None)
        },
    ));
}

fn confirmed(answer: &str) -> bool {
    matches!(answer.to_lowercase().as_str(), "y" | "yes")
}

fn invalid_selection() -> UserError {
    UserError("Invalid selection.".to_owned())
}

/// Starts the session in the background and selects its workspace.
fn start_session(
    model: &mut Model,
    project: String,
    workspace: String,
    prompt: Option<&str>,
) -> Result<Option<Message>> {
    let info = model.sesh.start(&project, &workspace, prompt)?;
    let message = format!("Started session '{}'.", info.id);
    Ok(model.done(message, Some(Row::Workspace { project, workspace })))
}

fn ask_new_name(model: &mut Model, project: String, on_target: bool) {
    let prompt = format!("New in '{project}'");
    model.ask(Input::new(prompt, "", move |model, name| {
        if on_target {
            ask_new_target(model, project, Some(name))?;
            Ok(None)
        } else {
            new_workspace(model, project, Some(&name), None)
        }
    }));
}

fn ask_new_target(model: &mut Model, project: String, name: Option<String>) -> Result<()> {
    let candidates = model
        .sesh
        .revision_targets(&project)?
        .into_iter()
        .map(|target| Candidate {
            display: target.clone(),
            value: target,
            detail: None,
        })
        .collect();
    let prompt = format!("New in '{project}' on");
    model.ask(Input::picker(prompt, candidates, move |model, target| {
        new_workspace(model, project, name.as_deref(), Some(&target))
    }));
    Ok(())
}

fn new_workspace(
    model: &mut Model,
    project: String,
    name: Option<&str>,
    revision: Option<&str>,
) -> Result<Option<Message>> {
    let workspace = model.sesh.new_workspace(&project, name, revision)?;
    let message = format!("Created workspace '{}'.", workspace.id);
    let select = Row::Workspace {
        project,
        workspace: workspace.name,
    };
    Ok(model.done(message, Some(select)))
}

fn clone_project(
    model: &mut Model,
    repo_root: &str,
    url: &str,
    name: Option<&str>,
) -> Result<Option<Message>> {
    let project = model.sesh.clone(repo_root, url, name)?;
    let message = format!("Cloned project '{}'.", project.name);
    Ok(model.done(message, Some(Row::Project(project.name))))
}

fn fetch(model: &mut Model) -> Result<Option<Message>> {
    let project = model.selected_project()?;
    model.sesh.fetch(&project)?;
    Ok(model.done(format!("Fetched project '{project}'."), None))
}
