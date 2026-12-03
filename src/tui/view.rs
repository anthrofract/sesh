use super::{Group, Input, Model, Panel, Row, command_tree::HelpGroup, picker::Picker};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    symbols::line,
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, Padding, Paragraph, Wrap},
};
use std::{iter, path::Path};

const SELECTION_COLOR: Color = Color::Rgb(40, 42, 54);
const FUZZY_HIGHLIGHT_COLOR: Color = Color::Rgb(0xC9, 0x8E, 0x56);
const BORDER_COLOR: Color = Color::DarkGray;
const HELP_COLUMN_GAP: usize = 4;
const WORKSPACE_WIDTH: usize = 25;

pub fn view(model: &mut Model, frame: &mut Frame) {
    let [log_area, right_area] =
        Layout::horizontal([Constraint::Percentage(50); 2]).areas(frame.area());
    // A gap between the divider and the right column.
    let right_area = Block::new().padding(Padding::left(1)).inner(right_area);
    let paragraph = model.panel.as_ref().and_then(panel_text).map(|text| {
        Paragraph::new(text)
            .block(panel_block())
            .wrap(Wrap { trim: false })
    });
    let picker_rows = match &model.panel {
        Some(Panel::Input(input)) => picker_rows(input, right_area.height),
        _ => 0,
    };
    // A blank line below the panel's content and top border.
    let panel_height = match (&model.panel, &paragraph) {
        // The input line, plus the candidates and a divider when there are any.
        (Some(Panel::Input(_)), _) => 3 + picker_rows + u16::from(picker_rows > 0),
        (_, Some(paragraph)) => paragraph.line_count(right_area.width) as u16 + 1,
        _ => 0,
    };
    let [header_area, _, list_area, panel_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(panel_height),
    ])
    .areas(right_area);
    frame.render_widget(header(model), header_area);
    let list = List::new(lines(model)).highlight_style(Style::new().bold().bg(SELECTION_COLOR));
    model.list_area = list_area;
    frame.render_stateful_widget(list, list_area, &mut model.cursor);
    let log = model
        .log
        .as_ref()
        .map(|(_, text)| text.clone())
        .unwrap_or_default();
    let log_block = Block::new()
        .borders(Borders::RIGHT)
        .border_style(BORDER_COLOR)
        .padding(Padding::right(1));
    frame.render_widget(Paragraph::new(log).block(log_block), log_area);
    if let Some(paragraph) = paragraph {
        frame.render_widget(paragraph, panel_area);
    }
    if let Some(Panel::Input(input)) = &model.panel {
        render_input(input, picker_rows, frame, panel_area);
    }
    // Joins the panel's top border to the divider, across the gap before the right column.
    if panel_height > 0 {
        let divider = log_area.right() - 1;
        let junction = [
            (divider, line::VERTICAL_RIGHT),
            (divider + 1, line::HORIZONTAL),
        ];
        for (x, symbol) in junction {
            frame.buffer_mut()[(x, panel_area.y)]
                .set_symbol(symbol)
                .set_fg(BORDER_COLOR);
        }
    }
}

fn panel_block() -> Block<'static> {
    Block::new().borders(Borders::TOP).border_style(BORDER_COLOR)
}

/// The text of every panel except an input, which `render_input` draws.
fn panel_text(panel: &Panel) -> Option<Text<'static>> {
    match panel {
        Panel::Help(groups) => Some(help_text(groups)),
        Panel::Output(text) => Some(indented(text).into()),
        Panel::Error(text) => Some(Text::from(indented(text)).red()),
        Panel::Input(_) => None,
    }
}

/// Candidates shown above the input line, keeping the whole panel within half the screen.
fn picker_rows(input: &Input, screen_height: u16) -> u16 {
    input.picker.as_ref().map_or(0, |picker| {
        (picker.matches.len() as u16).min((screen_height / 2).saturating_sub(4))
    })
}

/// The picker's candidates and a divider, if any, then the prompt in bold blue and the text field.
fn render_input(input: &Input, picker_rows: u16, frame: &mut Frame, area: Rect) {
    let block = panel_block();
    let [candidates_area, divider_area, line] = Layout::vertical([
        Constraint::Length(picker_rows),
        Constraint::Length(u16::from(picker_rows > 0)),
        Constraint::Length(1),
    ])
    .areas(block.inner(area));
    frame.render_widget(block, area);
    if let Some(picker) = &input.picker {
        render_candidates(picker, frame, candidates_area);
        frame.render_widget(panel_block(), divider_area);
    }
    let prompt = Line::from(format!(" {}: ", input.prompt)).blue().bold();
    let [prompt_area, text_area] = Layout::horizontal([
        Constraint::Length(prompt.width() as u16),
        Constraint::Fill(1),
    ])
    .areas(line);
    frame.render_widget(prompt, prompt_area);
    frame.render_widget(&input.textarea, text_area);
}

/// The window of matches containing the selected one, with matched characters highlighted.
fn render_candidates(picker: &Picker, frame: &mut Frame, area: Rect) {
    let rows = usize::from(area.height);
    let start = picker
        .selected
        .min(picker.matches.len().saturating_sub(rows));
    let visible = picker.matches.iter().enumerate().skip(start).take(rows);
    for (y, (index, m)) in (area.y..).zip(visible) {
        let selected = index == picker.selected;
        let style = if selected {
            Style::new().bg(SELECTION_COLOR)
        } else {
            Style::new()
        };
        let highlight = style.fg(FUZZY_HIGHLIGHT_COLOR).bold();
        let indicator = if selected {
            Span::styled(" > ", highlight)
        } else {
            Span::raw("   ")
        };
        let text = picker.display(m).chars().enumerate().map(|(i, c)| {
            let style = if m.positions.contains(&i) {
                highlight
            } else {
                style
            };
            Span::styled(c.to_string(), style)
        });
        let row = Rect {
            y,
            height: 1,
            ..area
        };
        let line = Line::from_iter(iter::once(indicator).chain(text));
        frame.render_widget(Paragraph::new(line).style(style), row);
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
    Line::from_iter(
        [
            ("session", model.session.clone()),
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
        .map(|row| match row {
            Row::Group(group) => {
                let label = match group {
                    Group::Active => "Active",
                    Group::Inactive => "Inactive",
                };
                let folded = model.folded_groups.contains(group);
                Line::from(vec![arrow(folded), " ".into(), label.yellow()])
            }
            Row::Project(name) => {
                let path = tilde(&model.project(name).path(), &model.home);
                let folded = model.folded.contains(name);
                Line::from(vec![
                    "  ".into(),
                    arrow(folded),
                    " ".into(),
                    path.dark_gray(),
                ])
            }
            Row::Workspace { project, workspace } => {
                let id = model.project(project).workspace_id(workspace);
                let current = id == model.session;
                let dot = if current {
                    "●".blue()
                } else if model.running.contains_key(&id) {
                    "●".light_green()
                } else {
                    "○".into()
                };
                let title = model.running.get(&id).cloned().flatten();
                let label = fit(&id, WORKSPACE_WIDTH);
                let label = if current { label.bold() } else { label.into() };
                let mut spans = vec!["      ".into(), dot, " ".into(), label];
                if let Some(title) = title {
                    spans.extend(["  ".into(), title.magenta()]);
                }
                Line::from(spans)
            }
        })
        .collect()
}

fn arrow(folded: bool) -> Span<'static> {
    if folded { "▸" } else { "▾" }.dark_gray()
}

/// Pads `text` to `width` characters, or truncates it with `…` as the last one.
fn fit(text: &str, width: usize) -> String {
    if text.chars().count() > width {
        let kept: String = text.chars().take(width - 1).collect();
        format!("{kept}…")
    } else {
        format!("{text:width$}")
    }
}

pub(super) fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}
