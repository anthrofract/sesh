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
};
use ratatui_textarea::{CursorMove, TextArea};
use std::{
    cmp::Reverse,
    collections::HashMap,
    env,
    path::PathBuf,
    time::{Duration, Instant},
};
use terminal::Terminal;
use view::{Screen, selection_color};

struct Model {
    sesh: Sesh,
    terminal: Terminal,
    running: HashMap<String, Session>,
    rows: Vec<Row>,
    session: String,
    home: PathBuf,
    selected: Option<usize>,
    /// The scroll offset includes section headings and the separator
    offset: usize,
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

enum Row {
    Task(String),
    Default { name: String, checkouts: usize },
}

impl Row {
    fn session(&self) -> &str {
        match self {
            Self::Task(name) | Self::Default { name, .. } => name,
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
            rows: Vec::new(),
            session: String::new(),
            home: env::home_dir().context("could not determine the home directory")?,
            selected: None,
            offset: 0,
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

    fn load(&mut self, select: Option<&str>) -> Result<()> {
        self.sesh.load()?;
        let result = match self.sesh.sessions() {
            Ok(sessions) => {
                self.running = sessions.running;
                self.session = sessions.current;
                Ok(())
            }
            Err(err) => Err(err),
        };
        let rows = self.build_rows();
        let index_of = |name: &str| rows.iter().position(|row| row.session() == name);
        self.selected = select
            .or_else(|| self.selected.map(|i| self.rows[i].session()))
            .and_then(index_of)
            .or_else(|| index_of(&self.session))
            .or_else(|| (!rows.is_empty()).then_some(0));
        self.rows = rows;
        self.last_refresh = Instant::now();
        result
    }

    fn can_auto_refresh(&self) -> bool {
        !matches!(self.panel, Some(Panel::Input(_))) && self.pending_keys.is_empty()
    }

    fn build_rows(&self) -> Vec<Row> {
        let tasks = self.sesh.tasks().list();
        let repos = self.sesh.repos().list();
        let mut rows = Vec::with_capacity(tasks.len() + repos.len());
        let attached = |row: &Row| self.running.get(row.session()).map(|s| s.last_attached);

        let mut counts = HashMap::<&str, usize>::new();
        for task in tasks {
            for repo in task.repos() {
                *counts.entry(repo).or_default() += 1;
            }
            rows.push(Row::Task(task.id().to_owned()));
        }
        // Tasks are already alphabetical; keep that order for inactive sessions and ties.
        rows.sort_by_key(|row| Reverse(attached(row)));

        rows.extend(repos.iter().map(|repo| Row::Default {
            name: repo.name().to_owned(),
            checkouts: counts.get(repo.name()).copied().unwrap_or_default(),
        }));
        rows[tasks.len()..].sort_by_cached_key(|row| {
            let repo = self.repo(row.session());
            let last_attached = attached(row);
            let last_op = if last_attached.is_none() {
                repo.last_operation()
            } else {
                None
            };
            (Reverse(last_attached), Reverse(last_op), repo.path())
        });
        rows
    }

    fn repo(&self, name: &str) -> &Repo {
        self.sesh
            .repos()
            .get(name)
            .expect("rows are rebuilt whenever repos change")
    }

    fn task(&self, id: &str) -> &Task {
        self.sesh
            .tasks()
            .get(id)
            .expect("rows are rebuilt whenever tasks change")
    }

    fn title(&self, row: &Row) -> Option<&str> {
        match row {
            Row::Task(id) => self.task(id).title(),
            Row::Default { name, .. } => self.running.get(name)?.title.as_deref(),
        }
    }

    fn selected(&self) -> Result<&Row> {
        let index = self
            .selected
            .ok_or_else(|| UserError("No session selected.".to_owned()))?;
        Ok(&self.rows[index])
    }

    fn selected_task(&self) -> Result<&Task> {
        match self.selected()? {
            Row::Task(id) => Ok(self.task(id)),
            Row::Default { .. } => bail!(UserError("Select a task.".to_owned())),
        }
    }

    fn repo_candidates(&self, task: Option<&Task>) -> Vec<Candidate> {
        let mut repos: Vec<_> = self
            .sesh
            .repos()
            .list()
            .iter()
            .filter(|repo| task.is_none_or(|task| !task.has_repo(repo.name())))
            .collect();
        repos.sort_unstable_by_key(|repo| repo.path());
        repos
            .into_iter()
            .map(|repo| Candidate {
                display: repo.name().to_owned(),
                value: repo.name().to_owned(),
                primary_offset: None,
                detail: Some(view::tilde(repo.path(), &self.home)),
            })
            .collect()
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
            self.list_area = screen.draw(frame, &mut self.offset, self.panel.as_mut());
        })
    }
}

#[derive(Clone, Copy)]
enum Message {
    Quit,
    Move(isize),
    ShowHelp,
    ClosePanel,
    Refresh,
    Open,
    New { named: bool, checkout: bool },
    Checkout { on_target: bool },
    DropRepo,
    Clone { named: bool },
    SubmitInput,
    Delete,
    DeleteSession,
    Click(Position),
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
                MouseEventKind::ScrollDown => Some(Message::Move(1)),
                MouseEventKind::ScrollUp => Some(Message::Move(-1)),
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

const NAVIGATION_HELP: [(&str, &str); 8] = [
    ("?", "Show help"),
    ("j/↓", "Move down"),
    ("k/↑", "Move up"),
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
        KeyCode::Char('j') | KeyCode::Down => Some(Message::Move(1)),
        KeyCode::Char('k') | KeyCode::Up => Some(Message::Move(-1)),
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
        Message::Move(delta) => {
            if let Some(index) = model.selected
                && let Some(next) = index.checked_add_signed(delta)
                && next < model.rows.len()
            {
                model.selected = Some(next);
            }
        }
        Message::Click(position) => click(model, position),
        Message::ShowHelp => show_help(model),
        Message::ClosePanel => {
            model.pending_keys.clear();
            model.panel = None;
        }
        Message::Find { open, active } => find(model, open, active),
        Message::Refresh => model.load(None)?,
        Message::Open => return open(model),
        Message::New { named, checkout } => {
            if checkout && model.sesh.repos().list().is_empty() {
                bail!(UserError("No repos available to check out.".to_owned()));
            }
            if !named {
                return new_task(model, None, checkout);
            }
            model.ask(Input::new(
                "Task name".to_owned(),
                "",
                move |model, name| new_task(model, Some(name), checkout),
            ));
        }
        Message::Checkout { on_target } => checkout(model, on_target)?,
        Message::DropRepo => drop_repo(model)?,
        Message::Clone { named } => ask_clone_url(model, named),
        Message::Start => {
            let name = model.selected()?.session().to_owned();
            return start_session(model, &name, None);
        }
        Message::StartWithPrompt => {
            let name = model.selected()?.session();
            if model.running.contains_key(name) {
                bail!(UserError::session_running(name));
            }
            model.sesh.check_prompt(name)?;
            let name = name.to_owned();
            model.ask(Input::new(
                format!("Prompt for '{name}'"),
                "",
                move |model, prompt| start_session(model, &name, Some(&prompt)),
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

fn click(model: &mut Model, position: Position) {
    if !model.list_area.contains(position) {
        return;
    }
    let line = model.offset + usize::from(position.y - model.list_area.y);
    if let Some(index) = view::row_index(line, model.sesh.tasks().list().len())
        && index < model.rows.len()
    {
        model.selected = Some(index);
    }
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
    let mut items: Vec<_> = model
        .rows
        .iter()
        .filter_map(|row| {
            let session = model.running.get(row.session());
            (!active || session.is_some()).then_some((row, session))
        })
        .collect();
    items.sort_unstable_by_key(|(row, session)| {
        (Reverse(session.map(|s| s.last_attached)), row.session())
    });
    let candidates = items
        .into_iter()
        .map(|(row, _)| {
            let (display, primary_offset) = match row {
                Row::Task(id) => {
                    let repos = model.task(id).repos();
                    let display = if repos.is_empty() {
                        id.clone()
                    } else {
                        format!("{id} ({})", repos.join(", "))
                    };
                    (display, Some(0))
                }
                Row::Default { name, .. } => {
                    let path = view::tilde(model.repo(name).path(), &model.home);
                    let offset = path.strip_suffix(name).map(|prefix| prefix.chars().count());
                    (path, offset)
                }
            };
            Candidate {
                display,
                primary_offset,
                value: row.session().to_owned(),
                detail: model.title(row).map(str::to_owned),
            }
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
            model.selected = model.rows.iter().position(|row| row.session() == id);
            Ok(open.then_some(Message::Open))
        },
    ));
}

fn open(model: &mut Model) -> Result<Option<Message>> {
    let Ok(row) = model.selected() else {
        return Ok(None);
    };
    model.sesh.open(&Runner::default(), row.session())?;
    Ok(Some(Message::Quit))
}

fn delete(model: &mut Model) -> Result<Option<Message>> {
    let Row::Task(task) = model.selected()? else {
        bail!(UserError(
            "Cannot delete a repo's default workspace.".to_owned()
        ));
    };
    let task = task.clone();
    let result = model.act(|sesh, runner| sesh.delete_task(runner, &task));
    let loaded = model.load(None);
    result?;
    loaded?;
    Ok(None)
}

fn delete_session(model: &mut Model) -> Result<Option<Message>> {
    let name = model.selected()?.session().to_owned();
    if !model.act(|sesh, runner| sesh.delete_session(runner, &name))? {
        bail!(UserError(format!("No session for '{name}'.")));
    }
    if name == model.session {
        model.selected = None;
    }
    Ok(Some(Message::Refresh))
}

fn checkout(model: &mut Model, on_target: bool) -> Result<()> {
    let task = model.selected_task()?;
    let candidates = model.repo_candidates(Some(task));
    let task = task.id().to_owned();
    if candidates.is_empty() {
        bail!(UserError(format!(
            "All repos are already checked out in '{task}'."
        )));
    }
    model.ask(Input::picker(
        format!("Checkout into '{task}'"),
        candidates,
        move |model, repo| {
            if !on_target {
                return checkout_repo(model, &task, &repo, None);
            }
            model.task(&task).available_checkout_path(&repo)?;
            let candidates = model
                .sesh
                .revision_targets(&repo)?
                .into_iter()
                .map(|target| Candidate {
                    display: target.clone(),
                    value: target,
                    primary_offset: None,
                    detail: None,
                })
                .collect();
            model.ask(Input::picker(
                format!("Revision for '{repo}'"),
                candidates,
                move |model, target| checkout_repo(model, &task, &repo, Some(&target)),
            ));
            Ok(None)
        },
    ));
    Ok(())
}

fn checkout_repo(
    model: &mut Model,
    task: &str,
    repo: &str,
    revision: Option<&str>,
) -> Result<Option<Message>> {
    model.act(|sesh, runner| sesh.checkout(runner, Some(task), repo, revision))?;
    model.load(Some(task))?;
    Ok(None)
}

fn drop_repo(model: &mut Model) -> Result<()> {
    let task = model.selected_task()?;
    let repos = task.repos();
    let task = task.id().to_owned();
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
            primary_offset: None,
            detail: None,
        })
        .collect();
    model.ask(Input::picker(
        format!("Drop repo from '{task}'"),
        candidates,
        move |model, repo| {
            model.act(|sesh, runner| sesh.drop_checkout(runner, Some(&task), &repo))?;
            model.load(Some(&task))?;
            Ok(None)
        },
    ));
    Ok(())
}

fn ask_clone_url(model: &mut Model, named: bool) {
    model.ask(Input::new("Clone URL".to_owned(), "", move |model, url| {
        if !named {
            model.sesh.check_repo_name(repo_name(&url))?;
        }
        ask_clone_repo_root(model, url, named);
        Ok(None)
    }));
}

fn ask_clone_repo_root(model: &mut Model, url: String, named: bool) {
    let repo_roots = model.sesh.repos().repo_roots().iter().filter_map(|root| {
        Some(Candidate {
            display: view::tilde(root, &model.home),
            value: root.file_name()?.to_str()?.to_owned(),
            primary_offset: None,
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

fn start_session(model: &mut Model, name: &str, prompt: Option<&str>) -> Result<Option<Message>> {
    model.act(|sesh, runner| sesh.start(runner, name, prompt))?;
    model.load(Some(name))?;
    Ok(None)
}

fn new_task(model: &mut Model, name: Option<String>, checkout: bool) -> Result<Option<Message>> {
    let create = |model: &mut Model, name: Option<String>, repos: &[String]| {
        let created =
            model.act(|sesh, runner| sesh.new_task(runner, name.as_deref(), repos, None))?;
        model.load(Some(&created.id))?;
        Ok(None)
    };
    if !checkout {
        return create(model, name, &[]);
    }
    if let Ok(Row::Default { name: repo, .. }) = model.selected() {
        let repo = repo.clone();
        return create(model, name, &[repo]);
    }
    if let Some(id) = &name {
        model.sesh.check_new_task(id)?;
    }
    model.ask(Input::picker(
        "Checkout repo".to_owned(),
        model.repo_candidates(None),
        move |model, repo| create(model, name, &[repo]),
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
    model.load(Some(&repo.name))?;
    Ok(None)
}
