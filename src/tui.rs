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
    style::Stylize,
    text::Line,
    widgets::List,
};
use std::{
    env,
    io::{self, Stdout, stdout},
    panic,
    path::Path,
};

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
    let mut terminal = Terminal::new()?;
    loop {
        terminal.draw(|frame| frame.render_widget(List::new(rows.clone()), frame.area()))?;
        if quit_pressed()? {
            break Ok(());
        }
    }
}

fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

fn quit_pressed() -> Result<bool> {
    Ok(matches!(
        event::read()?,
        Event::Key(key) if key.kind == KeyEventKind::Press && key.code == KeyCode::Char('q')
    ))
}

/// Full-screen terminal that is restored when dropped or on panic.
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
    // Run every step even if one fails, so raw mode is never left on.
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
