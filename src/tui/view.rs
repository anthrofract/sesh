use super::{Group, Input, Model, Panel, Row, command_tree::HelpGroup, picker::Picker};
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, Paragraph, Wrap},
};
use std::{iter, path::Path};
use terminal_colorsaurus::{Color as PaletteColor, ColorPalette};

const FUZZY_HIGHLIGHT_COLOR: Color = Color::LightYellow;
const BORDER_COLOR: Color = Color::DarkGray;
const HELP_COLUMN_GAP: usize = 4;

pub fn view(model: &mut Model, frame: &mut Frame) {
    let paragraph = model.panel.as_ref().and_then(panel_text).map(|text| {
        Paragraph::new(text)
            .block(panel_block())
            .wrap(Wrap { trim: false })
    });
    let (picker_rows, input_lines) = match &model.panel {
        Some(Panel::Input(input)) => (
            picker_rows(input, frame.area().height),
            input_lines(input, frame.area().width),
        ),
        _ => (0, Vec::new()),
    };
    // A blank line below the panel's content and top border
    let panel_height = match (&model.panel, &paragraph) {
        // The text field, plus the candidates and a divider when there are any
        (Some(Panel::Input(_)), _) => {
            2 + input_lines.len() as u16 + picker_rows + u16::from(picker_rows > 0)
        }
        (_, Some(paragraph)) => paragraph.line_count(frame.area().width) as u16 + 1,
        _ => 0,
    };
    let [header_area, _, list_area, panel_area] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Fill(1),
        Constraint::Length(panel_height),
    ])
    .areas(frame.area());
    frame.render_widget(header(model), header_area);
    let list =
        List::new(lines(model)).highlight_style(Style::new().bold().bg(model.selection_color));
    model.list_area = list_area;
    frame.render_stateful_widget(list, list_area, &mut model.cursor);
    if let Some(paragraph) = paragraph {
        frame.render_widget(paragraph, panel_area);
    }
    if let Some(Panel::Input(input)) = &model.panel {
        render_input(
            input,
            picker_rows,
            input_lines,
            model.selection_color,
            frame,
            panel_area,
        );
    }
}

fn panel_block() -> Block<'static> {
    Block::new()
        .borders(Borders::TOP)
        .border_style(BORDER_COLOR)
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

/// The prompt in bold blue, then the text with the cursor as a reversed cell, word-wrapped to rows
/// of `width` and indented one column like the other panels
fn input_lines(input: &Input, width: u16) -> Vec<Line<'static>> {
    let text = &input.textarea.lines()[0];
    let cursor = input.textarea.cursor().1;
    let end = (cursor == text.chars().count()).then_some(' ');
    let cells: Vec<_> = format!("{}: ", input.prompt)
        .chars()
        .map(|c| Span::from(c.to_string()).blue().bold())
        .chain(text.chars().chain(end).enumerate().map(|(i, c)| {
            let cell = Span::from(c.to_string());
            if i == cursor { cell.reversed() } else { cell }
        }))
        .collect();
    let row_width = usize::from(width.saturating_sub(1)).max(1);
    let is_space = |span: &Span| span.content.trim().is_empty();
    let mut rest = cells.as_slice();
    let mut lines = Vec::new();
    while !rest.is_empty() {
        let n = if rest.len() <= row_width || is_space(&rest[row_width]) {
            rest.len().min(row_width)
        } else {
            rest[..row_width]
                .iter()
                .rposition(is_space)
                .map_or(row_width, |i| i + 1)
        };
        let (row, tail) = rest.split_at(n);
        lines.push(Line::from_iter(
            iter::once(" ".into()).chain(row.iter().cloned()),
        ));
        rest = tail;
    }
    lines
}

/// The picker's candidates and a divider, if any, then the prompt and text.
fn render_input(
    input: &Input,
    picker_rows: u16,
    lines: Vec<Line<'static>>,
    selection_color: Color,
    frame: &mut Frame,
    area: Rect,
) {
    let block = panel_block();
    let [candidates_area, divider_area, input_area] = Layout::vertical([
        Constraint::Length(picker_rows),
        Constraint::Length(u16::from(picker_rows > 0)),
        Constraint::Length(lines.len() as u16),
    ])
    .areas(block.inner(area));
    frame.render_widget(block, area);
    if let Some(picker) = &input.picker {
        render_candidates(picker, selection_color, frame, candidates_area);
        frame.render_widget(panel_block(), divider_area);
    }
    frame.render_widget(Paragraph::new(lines), input_area);
}

/// The window of matches containing the selected one, with matched characters highlighted.
fn render_candidates(picker: &Picker, selection_color: Color, frame: &mut Frame, area: Rect) {
    let rows = usize::from(area.height);
    let start = picker
        .selected
        .min(picker.matches.len().saturating_sub(rows));
    let visible = picker.matches.iter().enumerate().skip(start).take(rows);
    for (y, (index, m)) in (area.y..).zip(visible) {
        let selected = index == picker.selected;
        let style = if selected {
            Style::new().bg(selection_color)
        } else {
            Style::new()
        };
        let highlight = style.fg(FUZZY_HIGHLIGHT_COLOR).bold();
        let indicator = if selected {
            Span::styled(" > ", highlight)
        } else {
            Span::raw("   ")
        };
        let candidate = picker.candidate(m);
        let text = candidate.display.chars().enumerate().map(|(i, c)| {
            let style = if m.positions.contains(&i) {
                highlight
            } else {
                style
            };
            Span::styled(c.to_string(), style)
        });
        let detail = candidate.detail.iter().flat_map(|detail| {
            let padding = picker.detail_column - candidate.display.chars().count();
            [
                Span::raw(" ".repeat(padding + 2)),
                Span::styled(detail.clone(), style.magenta()),
            ]
        });
        let row = Rect {
            y,
            height: 1,
            ..area
        };
        let line = Line::from_iter(iter::once(indicator).chain(text).chain(detail));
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
    let width = model
        .sesh
        .projects()
        .list()
        .iter()
        .flat_map(|project| {
            project
                .workspaces()
                .iter()
                .map(|workspace| project.workspace_id(workspace))
        })
        .filter(|id| model.running.contains_key(id))
        .map(|id| id.chars().count())
        .max()
        .unwrap_or(0);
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
                let path = tilde(model.project(name).path(), &model.home);
                let folded = model.folded.contains(name);
                let (dir, base) = path.split_at(path.rfind('/').map_or(0, |i| i + 1));
                Line::from(vec![
                    "  ".into(),
                    arrow(folded),
                    " ".into(),
                    dir.to_owned().light_blue(),
                    base.to_owned().light_blue().bold(),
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
                let title = model
                    .running
                    .get(&id)
                    .and_then(|session| session.title.clone());
                let label = format!("{id:width$}");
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

pub(super) fn tilde(path: &Path, home: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Row background tinted toward the terminal's foreground so it fits any theme
pub fn selection_color(palette: Option<&ColorPalette>) -> Color {
    // Gruvbox dark hard background and foreground, used when the query fails
    let fallback_background = PaletteColor::rgb(0x1616, 0x1616, 0x1616);
    let fallback_foreground = PaletteColor::rgb(0xebeb, 0xdbdb, 0xb2b2);
    let (background, foreground) = palette
        .map_or((&fallback_background, &fallback_foreground), |palette| {
            (&palette.background, &palette.foreground)
        });
    blend(background, foreground, 0.07)
}

fn blend(background: &PaletteColor, foreground: &PaletteColor, amount: f32) -> Color {
    let mix = |background: u16, foreground: u16| {
        let background = f32::from(background);
        let mixed = background + (f32::from(foreground) - background) * amount;
        (mixed / 257.0).round() as u8
    };
    Color::Rgb(
        mix(background.r, foreground.r),
        mix(background.g, foreground.g),
        mix(background.b, foreground.b),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::style::Modifier;
    use ratatui_textarea::CursorMove;

    fn render(prompt: &str, text: &str, cursor: Option<usize>, width: u16) -> Vec<String> {
        let mut input = Input::new(prompt.to_owned(), text, |_, _| Ok(None));
        if let Some(col) = cursor {
            input.textarea.move_cursor(CursorMove::Jump(0, col as u16));
        }
        input_lines(&input, width)
            .into_iter()
            .map(|line| {
                line.spans
                    .into_iter()
                    .map(|span| {
                        if span.style.add_modifier.contains(Modifier::REVERSED) {
                            format!("[{}]", span.content)
                        } else {
                            span.content.into_owned()
                        }
                    })
                    .collect()
            })
            .collect()
    }

    #[test]
    fn wraps_between_words_keeping_them_intact() {
        assert_eq!(
            render("Ask", "hello world everyone", None, 12),
            vec![" Ask: hello ", " world ", " everyone[ ]"],
        );
    }

    #[test]
    fn wraps_first_word_below_prompt_when_it_fits_a_full_row() {
        assert_eq!(
            render("Clone URL", "repository", None, 16),
            vec![" Clone URL: ", " repository[ ]"],
        );
    }

    #[test]
    fn splits_oversized_word_starting_on_a_fresh_row() {
        assert_eq!(
            render("URL", "https://example.com/foo", None, 11),
            vec![" URL: ", " https://ex", " ample.com/", " foo[ ]"],
        );
    }

    #[test]
    fn splits_oversized_word_on_later_row_starting_fresh() {
        assert_eq!(
            render("Ask", "hello ok supercalifragilistic", None, 12),
            vec![" Ask: hello ", " ok ", " supercalifr", " agilistic[ ]"],
        );
    }

    #[test]
    fn exact_width_oversized_word_has_no_extra_blank_row() {
        assert_eq!(
            render("URL", "0123456789", Some(0), 11),
            vec![" URL: ", " [0]123456789"],
        );
        assert_eq!(
            render("URL", "0123456789", None, 11),
            vec![" URL: ", " 0123456789", " [ ]"],
        );
    }

    #[test]
    fn end_cursor_wraps_without_pulling_preceding_word() {
        assert_eq!(
            render("P", "1234567", None, 11),
            vec![" P: 1234567", " [ ]"],
        );
    }

    #[test]
    fn cursor_on_space_at_wrap_boundary_stays_visible() {
        assert_eq!(
            render("Ask", "hello world", Some(5), 12),
            vec![" Ask: hello[ ]", " world"],
        );
    }

    #[test]
    fn wraps_long_prompt_before_input() {
        assert_eq!(
            render("Delete project 'foo'", "yes", None, 16),
            vec![" Delete project ", " 'foo': yes[ ]"],
        );
    }
}
