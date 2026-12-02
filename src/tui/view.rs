use super::{Model, Row};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::Line,
    widgets::List,
};
use std::path::Path;

const SELECTION_COLOR: Color = Color::Rgb(40, 42, 54);

pub fn view(model: &mut Model, frame: &mut Frame) {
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
            Row::Project { path, .. } => Line::from(tilde(path, &model.home).dark_gray()),
            Row::Workspace { workspace, .. } => {
                let running = if workspace.running {
                    "●".light_green()
                } else {
                    "○".into()
                };
                Line::from(vec![
                    "  ".into(),
                    running,
                    " ".into(),
                    workspace.id.clone().into(),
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
