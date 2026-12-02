use super::{Model, Panel, command_tree::HelpGroup};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Color, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, Paragraph, Wrap},
};
use std::{iter, path::Path};

const SELECTION_COLOR: Color = Color::Rgb(40, 42, 54);
const HELP_COLUMN_GAP: usize = 4;

pub fn view(model: &mut Model, frame: &mut Frame) {
    let panel = model.panel.as_ref().map(|panel| {
        let block = Block::new().borders(Borders::TOP).border_style(Color::Blue);
        Paragraph::new(panel_text(panel))
            .block(block)
            .wrap(Wrap { trim: false })
    });
    // The wrapped text and border, plus a blank line below.
    let panel_height = panel.as_ref().map_or(0, |paragraph| {
        paragraph.line_count(frame.area().width) as u16 + 1
    });
    let [header_area, _, list_area, panel_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(panel_height),
    ])
    .areas(frame.area());
    frame.render_widget(header(model), header_area);
    let list = List::new(lines(model)).highlight_style(Style::new().bold().bg(SELECTION_COLOR));
    frame.render_stateful_widget(list, list_area, &mut model.cursor);
    if let Some(paragraph) = panel {
        frame.render_widget(paragraph, panel_area);
    }
}

fn panel_text(panel: &Panel) -> Text<'static> {
    match panel {
        Panel::Help(groups) => help_text(groups),
        Panel::Output(text) => indented(text).into(),
        Panel::Error(text) => Text::from(indented(text)).red(),
    }
}

fn indented(text: &str) -> Vec<Line<'static>> {
    text.lines()
        .map(|line| Line::from(format!(" {line}")))
        .collect()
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
    let workspaces: usize = model
        .projects
        .list()
        .iter()
        .map(|project| project.workspaces().len())
        .sum();
    Line::from_iter(
        [
            ("session", model.session.clone()),
            ("projects", model.projects.list().len().to_string()),
            ("workspaces", workspaces.to_string()),
            ("running", model.running.len().to_string()),
        ]
        .into_iter()
        .flat_map(|(label, value)| [format!("{label}: ").blue(), value.green(), "  ".into()]),
    )
}

fn lines(model: &Model) -> Vec<Line<'static>> {
    model
        .rows
        .iter()
        .map(|row| {
            let project = model.project(row.project);
            match row.workspace {
                None => Line::from(tilde(&project.path(), &model.home).dark_gray()),
                Some(w) => {
                    let id = project.workspace_id(&project.workspaces()[w]);
                    let running = if model.running.contains(&id) {
                        "●".light_green()
                    } else {
                        "○".into()
                    };
                    Line::from(vec!["  ".into(), running, " ".into(), id.into()])
                }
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
