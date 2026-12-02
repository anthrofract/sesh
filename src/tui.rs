use crate::{
    actions::{self, WorkspaceInfo},
    project::Projects,
    session,
};
use anyhow::{Context, Result};
use ratatui::{
    Frame,
    backend::CrosstermBackend,
    crossterm::{
        cursor::Show,
        event::{self, Event, KeyCode, KeyEventKind},
        execute,
        terminal::{EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode},
    },
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{List, ListState},
};
use std::{
    env,
    io::{self, Stdout, stdout},
    panic,
    path::{Path, PathBuf},
};

const SELECTION_COLOR: Color = Color::Rgb(40, 42, 54);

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

fn view(model: &mut Model, frame: &mut Frame) {
    let [header_area, _, list_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
    ])
    .areas(frame.area());
    frame.render_widget(header(model), header_area);
    let list = List::new(lines(model)).highlight_style(Style::new().bold().bg(SELECTION_COLOR));
    frame.render_stateful_widget(list, list_area, &mut model.list);
}

fn header(model: &Model) -> Line<'static> {
    let workspaces = model.rows.iter().filter_map(|row| match row {
        Row::Workspace { workspace, .. } => Some(workspace),
        Row::Project { .. } => None,
    });
    let projects = model
        .rows
        .iter()
        .filter(|row| matches!(row, Row::Project { .. }));
    Line::from_iter(
        [
            ("session", model.session.clone()),
            ("projects", projects.count().to_string()),
            ("workspaces", workspaces.clone().count().to_string()),
            (
                "running",
                workspaces.filter(|w| w.running).count().to_string(),
            ),
        ]
        .into_iter()
        .flat_map(|(label, value)| [format!("{label}: ").blue(), value.green(), "  ".into()]),
    )
}

fn lines(model: &Model) -> Vec<Line<'static>> {
    model
        .rows
        .iter()
        .map(|row| match row {
            Row::Project { path, .. } => Line::from(tilde(path, &model.home).blue()),
            Row::Workspace { workspace, .. } => {
                let running = if workspace.running {
                    "✓".green()
                } else {
                    "✗".red()
                };
                Line::from(vec![
                    "  ".into(),
                    running,
                    " ".into(),
                    workspace.name.clone().yellow(),
                ])
            }
        })
        .collect()
}

fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn read_key() -> Result<Option<KeyCode>> {
    Ok(match event::read()? {
        Event::Key(key) if key.kind == KeyEventKind::Press => Some(key.code),
        _ => None,
    })
}

struct Terminal {
    backend: ratatui::Terminal<CrosstermBackend<Stdout>>,
}

impl Terminal {
    fn new() -> Result<Self> {
        install_panic_hook();
        let backend = ratatui::Terminal::new(CrosstermBackend::new(stdout()))?;
        let result = enable_raw_mode().and_then(|()| execute!(stdout(), EnterAlternateScreen));
        if result.is_err() {
            let _ = leave_terminal();
        }
        result?;
        Ok(Self { backend })
    }

    fn draw(&mut self, render: impl FnOnce(&mut Frame)) -> Result<()> {
        self.backend.draw(render)?;
        Ok(())
    }
}

impl Drop for Terminal {
    fn drop(&mut self) {
        let _ = leave_terminal();
    }
}

fn leave_terminal() -> io::Result<()> {
    let cursor = execute!(stdout(), Show);
    let screen = execute!(stdout(), LeaveAlternateScreen);
    let raw = disable_raw_mode();
    cursor.and(screen).and(raw)
}

fn install_panic_hook() {
    let original_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        let _ = leave_terminal();
        original_hook(panic_info);
    }));
}
