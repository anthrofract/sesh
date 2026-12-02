use crate::{
    actions::{self, ProjectInfo},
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
    projects: Vec<ProjectInfo>,
    session: String,
    home: PathBuf,
    list: ListState,
}

impl Model {
    fn new(projects: &Projects) -> Result<Self> {
        Ok(Self {
            projects: actions::list(projects)?,
            session: session::current(projects)?,
            home: env::home_dir().context("could not determine the home directory")?,
            list: ListState::default().with_selected(Some(0)),
        })
    }
}

pub fn run(projects: &Projects) -> Result<()> {
    let mut model = Model::new(projects)?;
    let mut terminal = Terminal::new()?;
    loop {
        terminal.draw(|frame| view(&mut model, frame))?;
        match read_key()? {
            Some(KeyCode::Char('q')) => break Ok(()),
            Some(KeyCode::Char('j') | KeyCode::Down) => model.list.select_next(),
            Some(KeyCode::Char('k') | KeyCode::Up) => model.list.select_previous(),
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
    let list = List::new(rows(model)).highlight_style(Style::new().bold().bg(SELECTION_COLOR));
    frame.render_stateful_widget(list, list_area, &mut model.list);
}

fn header(model: &Model) -> Line<'static> {
    let workspaces = model
        .projects
        .iter()
        .flat_map(|project| &project.workspaces);
    Line::from_iter(
        [
            ("session", model.session.clone()),
            ("projects", model.projects.len().to_string()),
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

fn rows(model: &Model) -> Vec<Line<'static>> {
    let mut rows = Vec::new();
    for project in &model.projects {
        rows.push(Line::from(tilde(&project.path, &model.home).blue()));
        for workspace in &project.workspaces {
            let running = if workspace.running {
                "✓".green()
            } else {
                "✗".red()
            };
            rows.push(Line::from(vec![
                "  ".into(),
                running,
                " ".into(),
                workspace.name.clone().yellow(),
            ]));
        }
    }
    rows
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
