use crate::{actions, project::Projects};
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
    style::{Color, Style, Stylize},
    text::Line,
    widgets::{List, ListState},
};
use std::{
    env,
    io::{self, Stdout, stdout},
    panic,
    path::Path,
};

const SELECTION_COLOR: Color = Color::Rgb(40, 42, 54);

pub fn run(projects: &Projects) -> Result<()> {
    let home = env::home_dir().context("could not determine the home directory")?;
    let mut rows = Vec::new();
    for project in actions::list(projects)? {
        rows.push(Line::from(tilde(&project.path, &home).blue()));
        for workspace in project.workspaces {
            let running = if workspace.running {
                "✓".green()
            } else {
                "✗".red()
            };
            rows.push(Line::from(vec![
                "  ".into(),
                running,
                " ".into(),
                workspace.name.yellow(),
            ]));
        }
    }
    let list = List::new(rows).highlight_style(Style::new().bold().bg(SELECTION_COLOR));
    let mut state = ListState::default().with_selected(Some(0));
    let mut terminal = Terminal::new()?;
    loop {
        terminal
            .draw(|frame| frame.render_stateful_widget(list.clone(), frame.area(), &mut state))?;
        match read_key()? {
            Some(KeyCode::Char('q')) => break Ok(()),
            Some(KeyCode::Char('j') | KeyCode::Down) => state.select_next(),
            Some(KeyCode::Char('k') | KeyCode::Up) => state.select_previous(),
            _ => {}
        }
    }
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
