use super::{Model, Panel, Row, command_tree::HelpGroup};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, Paragraph},
};
use std::{iter, path::Path};

const SELECTION_COLOR: Color = Color::Rgb(40, 42, 54);
const HELP_COLUMN_GAP: usize = 4;

pub fn view(model: &mut Model, frame: &mut Frame) {
    let panel = model.panel.as_ref().map(panel_text);
    // Extra lines for the panel's top border and a blank line below it.
    let panel_height = panel.as_ref().map_or(0, |text| text.height() as u16 + 2);
    let [header_area, _, list_area, panel_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(panel_height),
    ])
    .areas(frame.area());
    frame.render_widget(header(model), header_area);
    let list = List::new(lines(model)).highlight_style(Style::new().bold().bg(SELECTION_COLOR));
    frame.render_stateful_widget(list, list_area, &mut model.list);
    if let Some(text) = panel {
        let block = Block::new().borders(Borders::TOP).border_style(Color::Blue);
        frame.render_widget(Paragraph::new(text).block(block), panel_area);
    }
}

fn panel_text(panel: &Panel) -> Text<'static> {
    match panel {
        Panel::Help(groups) => help_text(groups),
    }
}

fn help_text(groups: &[HelpGroup]) -> Text<'static> {
    let columns: Vec<Vec<Line>> = groups
        .iter()
        .map(|group| {
            let key_width = group
                .entries
                .iter()
                .map(|(key, _)| key.chars().count())
                .max()
                .unwrap_or(0);
            iter::once(Line::from(group.title.clone().blue()))
                .chain(group.entries.iter().map(|(key, description)| {
                    Line::from(vec![
                        format!("{key:key_width$}").green(),
                        " ".into(),
                        description.clone().into(),
                    ])
                }))
                .collect()
        })
        .collect();
    let height = columns.iter().map(Vec::len).max().unwrap_or(0);
    (0..height)
        .map(|row| {
            let cells = columns.iter().flat_map(|column| {
                let width = column.iter().map(Line::width).max().unwrap_or(0) + HELP_COLUMN_GAP;
                let line = column.get(row).cloned().unwrap_or_default();
                let padding = " ".repeat(width - line.width());
                line.spans.into_iter().chain([Span::raw(padding)])
            });
            Line::from_iter(iter::once(Span::raw(" ")).chain(cells))
        })
        .collect()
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
