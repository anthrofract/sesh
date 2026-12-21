mod command_tree;
mod feedback;
mod picker;
mod terminal;
mod view;

use crate::{
    command::{Entry, Runner},
    error::UserError,
    multiplexer::Session,
    repo::{Repo, repo_name},
    sesh::Sesh,
    task::Task,
};
use anyhow::{Context, Result, bail};
use command_tree::{CommandTree, HelpGroup, Lookup};
use feedback::Scroll;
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
    env,
    path::PathBuf,
    time::{Duration, Instant, SystemTime},
};
use terminal::Terminal;
use view::{Screen, selection_color};

struct Model {
    sesh: Sesh,
    terminal: Terminal,
    running: HashMap<String, Session>,
    last_operations: HashMap<String, SystemTime>,
    rows: Vec<Row>,
    folded: HashSet<Heading>,
    folded_groups: HashSet<Group>,
    session: String,
    home: PathBuf,
    cursor: ListState,
    list_area: Rect,
    commands: CommandTree,
    pending_keys: Vec<KeyCode>,
    panel: Option<Panel>,
    selection_color: Color,
    last_refresh: Instant,
    quit: bool,
}

enum Panel {
    Help(Vec<HelpGroup>),
    Commands { entries: Vec<Entry>, scroll: Scroll },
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

#[derive(Clone, PartialEq, Eq, Hash)]
enum Heading {
    All,
    NoRepo,
    Repo(String),
}

#[derive(Clone, PartialEq)]
enum Row {
    Group(Group),
    Heading(Heading),
    Default(String),
    Task { heading: Heading, task: String },
}

impl Row {
    fn session(&self) -> Option<&str> {
        match self {
            Self::Default(repo) => Some(repo),
            Self::Task { task, .. } => Some(task),
            _ => None,
        }
    }
}

impl Model {
    fn new(sesh: Sesh) -> Result<Self> {
        let terminal = Terminal::new()?;
        let color_palette = terminal.query_color_palette();
        let mut model = Self {
            sesh,
            terminal,
            running: HashMap::new(),
            last_operations: HashMap::new(),
            rows: Vec::new(),
            folded: HashSet::new(),
            folded_groups: HashSet::new(),
            session: String::new(),
            home: env::home_dir().context("could not determine the home directory")?,
            cursor: ListState::default(),
            list_area: Rect::ZERO,
            commands: CommandTree::new(),
            pending_keys: Vec::new(),
            panel: None,
            selection_color: selection_color(color_palette.as_ref()),
            last_refresh: Instant::now(),
            quit: false,
        };
        model.load(None)?;
        Ok(model)
    }

    fn load(&mut self, select: Option<Row>) -> Result<()> {
        self.sesh.load()?;
        let selected = select.or_else(|| self.selected().cloned());
        self.last_operations = self
            .sesh
            .repos()
            .list()
            .iter()
            .filter_map(|repo| Some((repo.name().to_owned(), repo.last_operation()?)))
            .collect();
        let result = match self.sesh.sessions() {
            Ok(sessions) => {
                self.running = sessions.running;
                self.session = sessions.current;
                Ok(())
            }
            Err(err) => Err(err),
        };
        self.build_rows(selected);
        self.last_refresh = Instant::now();
        result
    }

    fn can_auto_refresh(&self) -> bool {
        !matches!(self.panel, Some(Panel::Input(_))) && self.pending_keys.is_empty()
    }

    fn build_rows(&mut self, selected: Option<Row>) {
        let selected_heading = match &selected {
            Some(Row::Task { heading, .. }) => {
                self.folded.remove(heading);
                Some(heading.clone())
            }
            Some(Row::Default(repo)) => {
                let heading = Heading::Repo(repo.clone());
                self.folded.remove(&heading);
                Some(heading)
            }
            Some(Row::Heading(heading)) => Some(heading.clone()),
            _ => None,
        };
        let mut rows = Vec::new();
        for (group, headings) in self.groups() {
            rows.push(Row::Group(group));
            if selected_heading
                .as_ref()
                .is_some_and(|heading| headings.contains(heading))
            {
                self.folded_groups.remove(&group);
            }
            if self.folded_groups.contains(&group) {
                continue;
            }
            for heading in headings {
                if self.folded.contains(&heading) {
                    rows.push(Row::Heading(heading));
                    continue;
                }
                rows.push(Row::Heading(heading.clone()));
                if let Heading::Repo(repo) = &heading {
                    rows.push(Row::Default(repo.clone()));
                }
                rows.extend(self.matching_tasks(&heading).map(|task| Row::Task {
                    heading: heading.clone(),
                    task: task.id().to_owned(),
                }));
            }
        }
        self.rows = rows;
        let index = selected
            .and_then(|selected| self.rows.iter().position(|row| *row == selected))
            .or_else(|| {
                self.rows
                    .iter()
                    .position(|row| row.session() == Some(self.session.as_str()))
            })
            .unwrap_or(0);
        self.cursor.select(Some(index));
    }

    fn matching_tasks<'a>(&'a self, heading: &'a Heading) -> impl Iterator<Item = &'a Task> {
        self.sesh
            .tasks()
            .list()
            .iter()
            .filter(move |task| match heading {
                Heading::All => true,
                Heading::NoRepo => !task
                    .repos()
                    .iter()
                    .any(|repo| self.sesh.repos().get(repo).is_ok()),
                Heading::Repo(name) => task.has_repo(name),
            })
    }

    fn groups(&self) -> [(Group, Vec<Heading>); 2] {
        let repos = self
            .sesh
            .repos()
            .list()
            .iter()
            .map(|repo| Heading::Repo(repo.name().to_owned()));
        let (mut active, mut inactive): (Vec<_>, Vec<_>) = [Heading::All, Heading::NoRepo]
            .into_iter()
            .chain(repos)
            .partition(|heading| self.group(heading) == Group::Active);
        for headings in [&mut active, &mut inactive] {
            headings.sort_by_cached_key(|heading| {
                let (last_op, path) = match heading {
                    Heading::All | Heading::NoRepo => (None, None),
                    Heading::Repo(name) => {
                        (self.last_operations.get(name), Some(self.repo(name).path()))
                    }
                };
                (
                    *heading != Heading::All,
                    Reverse((self.last_attached(heading), last_op)),
                    path,
                )
            });
        }
        [(Group::Active, active), (Group::Inactive, inactive)]
    }

    fn last_attached(&self, heading: &Heading) -> Option<u64> {
        let default = match heading {
            Heading::Repo(name) => self.running.get(name).map(|session| session.last_attached),
            Heading::All | Heading::NoRepo => None,
        };
        self.matching_tasks(heading)
            .filter_map(|task| self.running.get(task.id()))
            .map(|session| session.last_attached)
            .chain(default)
            .max()
    }

    fn group(&self, heading: &Heading) -> Group {
        if self.last_attached(heading).is_some() {
            Group::Active
        } else {
            Group::Inactive
        }
    }

    fn repo(&self, name: &str) -> &Repo {
        self.sesh
            .repos()
            .get(name)
            .expect("rows are rebuilt whenever repos change")
    }

    fn selected(&self) -> Option<&Row> {
        self.rows.get(self.cursor.selected()?)
    }

    fn selected_heading(&self) -> Result<Heading> {
        match self.selected() {
            Some(Row::Heading(heading) | Row::Task { heading, .. }) => Ok(heading.clone()),
            Some(Row::Default(repo)) => Ok(Heading::Repo(repo.clone())),
            _ => bail!(invalid_selection()),
        }
    }

    fn selected_session(&self) -> Result<(Row, String)> {
        let Some(row) = self.selected() else {
            bail!(invalid_selection());
        };
        let Some(name) = row.session() else {
            bail!(invalid_selection());
        };
        Ok((row.clone(), name.to_owned()))
    }

    fn selected_task(&self) -> Result<(Heading, String)> {
        match self.selected() {
            Some(Row::Task { heading, task }) => Ok((heading.clone(), task.clone())),
            _ => bail!(invalid_selection()),
        }
    }

    fn session_row(&self, id: &str) -> Option<Row> {
        if self.sesh.repos().get(id).is_ok() {
            return Some(Row::Default(id.to_owned()));
        }
        let task = self.sesh.tasks().get(id).ok()?;
        let heading = task
            .repos()
            .iter()
            .find(|repo| self.sesh.repos().get(repo).is_ok())
            .map_or(Heading::NoRepo, |repo| Heading::Repo(repo.clone()));
        Some(Row::Task {
            heading,
            task: id.to_owned(),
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

    fn draw(&mut self) -> Result<()> {
        let screen = Screen::new(self);
        self.terminal.draw(|frame| {
            self.list_area = screen.draw(frame, &mut self.cursor, self.panel.as_mut());
        })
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
    New { named: bool },
    NewEmpty { named: bool },
    Checkout { on_target: bool },
    DropRepo,
    Clone { named: bool },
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

pub fn run(sesh: Sesh, keys: Option<&str>, refresh_interval: Option<Duration>) -> Result<()> {
    let mut model = Model::new(sesh)?;
    // Run in the home dir, so deleting a task can't remove the cwd
    env::set_current_dir(&model.home).context("could not change to the home directory")?;
    for key in keys.into_iter().flat_map(str::chars) {
        let next = message(&mut model, KeyEvent::from(KeyCode::Char(key)));
        handle(&mut model, next)?;
    }
    while !model.quit {
        model.draw()?;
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
            // Keep the failed command and its diagnostic instead of repeating it as an error
            Err(_)
                if !matches!(message, Message::Refresh)
                    && matches!(&model.panel, Some(Panel::Commands { entries, .. })
                    if entries.last().is_some_and(|entry| entry.success == Some(false))) =>
            {
                None
            }
            Err(err) => {
                model.panel = Some(Panel::Error(err.downcast::<UserError>()?.0));
                None
            }
        };
    }
    Ok(())
}

const NAVIGATION_HELP: [(&str, &str); 9] = [
    ("?", "Show help"),
    ("j/↓", "Move down"),
    ("k/↑", "Move up"),
    ("Tab", "Toggle fold"),
    ("PgUp/PgDn", "Scroll command output"),
    ("Bksp", "Refresh"),
    ("/", "Find session"),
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
        KeyCode::PageUp | KeyCode::PageDown => {
            if let Some(Panel::Commands { scroll, .. }) = &mut model.panel {
                scroll.page(key == KeyCode::PageUp);
            }
            None
        }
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
        Message::Refresh => model.load(None)?,
        Message::Open => return open(model),
        Message::New { named } => {
            let heading = model.selected_heading()?;
            return new_task(model, heading, named);
        }
        Message::NewEmpty { named } => return new_task(model, Heading::NoRepo, named),
        Message::Checkout { on_target } => checkout(model, on_target)?,
        Message::DropRepo => drop_repo(model)?,
        Message::Clone { named } => ask_clone_url(model, named),
        Message::Start => {
            let (row, name) = model.selected_session()?;
            return start_session(model, row, name, None);
        }
        Message::StartWithPrompt => {
            let (row, name) = model.selected_session()?;
            model.ask(Input::new(
                format!("Prompt for '{name}'"),
                "",
                move |model, prompt| start_session(model, row, name, Some(&prompt)),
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

/// On a task, fold its heading
fn toggle_fold(model: &mut Model) {
    let selected = match model.selected().cloned() {
        Some(Row::Group(group)) => {
            if !model.folded_groups.remove(&group) {
                model.folded_groups.insert(group);
            }
            Some(Row::Group(group))
        }
        Some(Row::Heading(heading)) => {
            if !model.folded.remove(&heading) {
                model.folded.insert(heading.clone());
            }
            Some(Row::Heading(heading))
        }
        Some(Row::Default(repo)) => {
            let heading = Heading::Repo(repo);
            model.folded.insert(heading.clone());
            Some(Row::Heading(heading))
        }
        Some(Row::Task { heading, .. }) => {
            model.folded.insert(heading.clone());
            Some(Row::Heading(heading))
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

fn find(model: &mut Model, open: bool, active: bool) {
    model.pending_keys.clear();
    let tasks = model.sesh.tasks().list().iter().map(|task| {
        let display = if task.repos().is_empty() {
            task.id().to_owned()
        } else {
            format!("{} ({})", task.id(), task.repos().join(", "))
        };
        (task.id(), display, model.running.get(task.id()))
    });
    let defaults = model.sesh.repos().list().iter().map(|repo| {
        (
            repo.name(),
            view::tilde(repo.path(), &model.home),
            model.running.get(repo.name()),
        )
    });
    let mut items: Vec<_> = tasks
        .chain(defaults)
        .filter(|(_, _, session)| !active || session.is_some())
        .collect();
    items.sort_unstable_by_key(|(id, _, session)| (Reverse(session.map(|s| s.last_attached)), *id));
    let candidates = items
        .into_iter()
        .map(|(id, display, session)| Candidate {
            display,
            value: id.to_owned(),
            detail: session.and_then(|s| s.title.clone()),
        })
        .collect();
    let prompt = match (open, active) {
        (true, true) => "Open active session",
        (true, false) => "Open session",
        (false, _) => "Find session",
    };
    model.ask(Input::picker(
        prompt.to_owned(),
        candidates,
        move |model, id| {
            let row = model.session_row(&id);
            model.build_rows(row);
            Ok(open.then_some(Message::Open))
        },
    ));
}

fn open(model: &mut Model) -> Result<Option<Message>> {
    let Some(name) = model.selected().and_then(Row::session) else {
        return Ok(None);
    };
    model.sesh.open(&Runner::default(), name)?;
    Ok(Some(Message::Quit))
}

fn delete(model: &mut Model) -> Result<Option<Message>> {
    match model.selected().cloned() {
        Some(Row::Task { heading, task }) => {
            let result = model.act(|sesh, runner| sesh.delete_task(runner, &task));
            let loaded = model.load(Some(Row::Heading(heading)));
            result?;
            loaded?;
        }
        Some(Row::Default(_)) => {
            bail!(UserError(
                "Cannot delete a repo's default workspace.".to_owned()
            ));
        }
        _ => bail!(invalid_selection()),
    }
    Ok(None)
}

fn delete_session(model: &mut Model) -> Result<Option<Message>> {
    let (_, name) = model.selected_session()?;
    if !model.act(|sesh, runner| sesh.delete_session(runner, &name))? {
        bail!(UserError(format!("No session for '{name}'.")));
    }
    Ok(Some(Message::Refresh))
}

fn checkout(model: &mut Model, on_target: bool) -> Result<()> {
    let (heading, task) = model.selected_task()?;
    let task_obj = model.sesh.tasks().get(&task)?;
    let mut repos: Vec<_> = model
        .sesh
        .repos()
        .list()
        .iter()
        .filter(|repo| !task_obj.has_repo(repo.name()))
        .collect();
    if repos.is_empty() {
        bail!(UserError(format!(
            "All repos are already checked out in '{task}'."
        )));
    }
    repos.sort_unstable_by_key(|repo| repo.path());
    let candidates = repos
        .into_iter()
        .map(|repo| Candidate {
            display: repo.name().to_owned(),
            value: repo.name().to_owned(),
            detail: Some(view::tilde(repo.path(), &model.home)),
        })
        .collect();
    model.ask(Input::picker(
        format!("Checkout into '{task}'"),
        candidates,
        move |model, repo| {
            let next_heading = if heading == Heading::All {
                Heading::All
            } else {
                Heading::Repo(repo.clone())
            };
            with_revision(model, repo, on_target, move |model, repo, revision| {
                model.act(|sesh, runner| sesh.checkout(runner, Some(&task), &repo, revision))?;
                model.load(Some(Row::Task {
                    heading: next_heading,
                    task,
                }))?;
                Ok(None)
            })
        },
    ));
    Ok(())
}

fn drop_repo(model: &mut Model) -> Result<()> {
    let (heading, task) = model.selected_task()?;
    let repos = model.sesh.tasks().get(&task)?.repos();
    if repos.is_empty() {
        bail!(UserError(format!(
            "Task '{task}' has no checked-out repos."
        )));
    }
    let candidates = repos
        .iter()
        .map(|repo| Candidate {
            display: repo.clone(),
            value: repo.clone(),
            detail: None,
        })
        .collect();
    model.ask(Input::picker(
        format!("Drop repo from '{task}'"),
        candidates,
        move |model, repo| {
            let updated =
                model.act(|sesh, runner| sesh.drop_checkout(runner, Some(&task), &repo))?;
            let heading = match heading {
                Heading::All => Heading::All,
                Heading::Repo(ref name) if *name != repo => heading,
                _ => updated
                    .repos
                    .into_iter()
                    .find(|c| model.sesh.repos().get(&c.name).is_ok())
                    .map_or(Heading::NoRepo, |c| Heading::Repo(c.name)),
            };
            model.load(Some(Row::Task { heading, task }))?;
            Ok(None)
        },
    ));
    Ok(())
}

fn ask_clone_url(model: &mut Model, named: bool) {
    model.ask(Input::new("Clone URL".to_owned(), "", move |model, url| {
        ask_clone_repo_root(model, url, named);
        Ok(None)
    }));
}

fn ask_clone_repo_root(model: &mut Model, url: String, named: bool) {
    let repo_roots = model.sesh.repos().repo_roots().iter().filter_map(|root| {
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
                return clone_repo(model, &repo_root, &url, None);
            }
            let name = repo_name(&url).to_owned();
            model.ask(Input::new(
                "Repo name".to_owned(),
                &name,
                move |model, name| clone_repo(model, &repo_root, &url, Some(&name)),
            ));
            Ok(None)
        },
    ));
}

fn invalid_selection() -> UserError {
    UserError("Invalid selection.".to_owned())
}

fn start_session(
    model: &mut Model,
    row: Row,
    name: String,
    prompt: Option<&str>,
) -> Result<Option<Message>> {
    model.act(|sesh, runner| sesh.start(runner, &name, prompt))?;
    model.load(Some(row))?;
    Ok(None)
}

fn new_task(model: &mut Model, heading: Heading, named: bool) -> Result<Option<Message>> {
    let create = move |model: &mut Model, name: Option<&str>| {
        let repos = match &heading {
            Heading::All | Heading::NoRepo => &[][..],
            Heading::Repo(repo) => std::slice::from_ref(repo),
        };
        let created = model.act(|sesh, runner| sesh.new_task(runner, name, repos, None))?;
        model.load(Some(Row::Task {
            heading,
            task: created.id,
        }))?;
        Ok(None)
    };
    if !named {
        return create(model, None);
    }
    model.ask(Input::new(
        "Task name".to_owned(),
        "",
        move |model, name| create(model, Some(&name)),
    ));
    Ok(None)
}

fn with_revision(
    model: &mut Model,
    repo: String,
    on_target: bool,
    action: impl FnOnce(&mut Model, String, Option<&str>) -> Result<Option<Message>> + 'static,
) -> Result<Option<Message>> {
    if !on_target {
        return action(model, repo, None);
    }
    let candidates = model
        .sesh
        .revision_targets(&repo)?
        .into_iter()
        .map(|target| Candidate {
            display: target.clone(),
            value: target,
            detail: None,
        })
        .collect();
    model.ask(Input::picker(
        format!("Revision for '{repo}'"),
        candidates,
        move |model, target| action(model, repo, Some(&target)),
    ));
    Ok(None)
}

fn clone_repo(
    model: &mut Model,
    repo_root: &str,
    url: &str,
    name: Option<&str>,
) -> Result<Option<Message>> {
    let repo = model.act(|sesh, runner| sesh.clone_repo(runner, repo_root, url, name))?;
    model.load(Some(Row::Heading(Heading::Repo(repo.name))))?;
    Ok(None)
}
