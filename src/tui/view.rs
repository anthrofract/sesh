use super::{
    Entry, Input, Model, Panel, Row, Scroll,
    command_tree::HelpGroup,
    picker::{Match, Picker},
};
use ansi_to_tui::IntoText;
use ratatui::{
    Frame,
    layout::{Constraint, Layout, Rect},
    style::{Color, Style, Stylize},
    text::{Line, Span, Text},
    widgets::{Block, Borders, List, ListState, Paragraph, Wrap},
};
use std::{iter, path::Path};
use terminal_colorsaurus::{Color as PaletteColor, ColorPalette};

const FUZZY_HIGHLIGHT_COLOR: Color = Color::LightYellow;
const BORDER_COLOR: Color = Color::DarkGray;
const HELP_COLUMN_GAP: usize = 4;

const SPINNER: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// The list stays visible while the action worker borrows Sesh
pub(super) struct Screen {
    header: Line<'static>,
    list: List<'static>,
    selected: Option<usize>,
    task_count: usize,
    selection_color: Color,
}

impl Screen {
    pub fn new(model: &Model) -> Self {
        let task_count = model.sesh.tasks().list().len();
        Self {
            header: header(model),
            list: List::new(lines(model, task_count))
                .highlight_style(Style::new().bold().bg(model.selection_color)),
            selected: model.selected,
            task_count,
            selection_color: model.selection_color,
        }
    }

    fn layout(&self, frame: &mut Frame, offset: &mut usize, panel_height: u16) -> (Rect, Rect) {
        let [header, _, list, panel] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(panel_height),
        ])
        .areas(frame.area());
        frame.render_widget(&self.header, header);
        // Selection indexes sessions, but scrolling and mouse positions count every line.
        let selected = self
            .selected
            .map(|row| row + if row < self.task_count { 1 } else { 3 });
        let last_offset = self.list.len().saturating_sub(usize::from(list.height));
        let start = match self.selected {
            None | Some(0) => 0,
            Some(_) => (*offset).min(last_offset),
        };
        let mut visual = ListState::default()
            .with_selected(selected)
            .with_offset(start);
        frame.render_stateful_widget(&self.list, list, &mut visual);
        *offset = visual.offset();
        (list, panel)
    }

    pub fn draw_commands(
        &self,
        frame: &mut Frame,
        offset: &mut usize,
        entries: &[Entry],
        scroll: &mut Scroll,
    ) -> Rect {
        let area = frame.area();
        let paragraph = command_paragraph(entries, frame.count());
        let rows = paragraph.line_count(area.width).min(u16::MAX as usize) as u16;
        let height = rows.saturating_add(2).min(area.height.saturating_sub(4));
        let (list, panel) = self.layout(frame, offset, height);
        scroll.height = panel.height.saturating_sub(2);
        let bottom = rows.saturating_sub(scroll.height);
        scroll.back = scroll.back.min(bottom);
        frame.render_widget(
            paragraph
                .block(panel_block())
                .scroll((bottom - scroll.back, 0)),
            panel,
        );
        list
    }

    pub fn draw(&self, frame: &mut Frame, offset: &mut usize, panel: Option<&mut Panel>) -> Rect {
        if let Some(Panel::Commands { entries, scroll }) = panel {
            return self.draw_commands(frame, offset, entries, scroll);
        }
        let panel = panel.as_deref();
        let paragraph = panel.and_then(panel_text).map(|text| {
            Paragraph::new(text)
                .block(panel_block())
                .wrap(Wrap { trim: false })
        });
        let (picker_rows, input_lines) = match panel {
            Some(Panel::Input(input)) => (
                picker_rows(input, frame.area().height),
                input_lines(input, frame.area().width),
            ),
            _ => (0, Vec::new()),
        };
        // A blank line below the panel's content and top border
        let panel_height = match (panel, &paragraph) {
            // The text field, plus the candidates and a divider when there are any
            (Some(Panel::Input(_)), _) => {
                2 + input_lines.len() as u16 + picker_rows + u16::from(picker_rows > 0)
            }
            (_, Some(paragraph)) => paragraph.line_count(frame.area().width) as u16 + 1,
            _ => 0,
        };
        let (list_area, panel_area) = self.layout(frame, offset, panel_height);
        if let Some(paragraph) = paragraph {
            frame.render_widget(paragraph, panel_area);
        }
        if let Some(Panel::Input(input)) = panel {
            render_input(
                input,
                picker_rows,
                input_lines,
                self.selection_color,
                frame,
                panel_area,
            );
        }
        list_area
    }
}

fn command_paragraph(entries: &[Entry], frame: usize) -> Paragraph<'_> {
    let mut text = Text::default();
    for entry in entries {
        if !text.lines.is_empty() {
            text.push_line("");
        }
        let failed = entry.success == Some(false);
        let prompt = if failed {
            " ❯ ".red()
        } else {
            " ❯ ".yellow()
        };
        text.push_line(Line::from(vec![prompt, entry.command.as_str().into()]));
        let output = entry.output.trim_end_matches(['\r', '\n']);
        if !output.is_empty() {
            text.push_line("");
            let output = if output.contains('\x1b') {
                entry.output.to_text().unwrap_or_else(|_| Text::raw(output))
            } else {
                Text::raw(output)
            };
            for mut line in output.lines {
                line.spans.insert(0, Span::raw(" "));
                text.push_line(if failed { line.red() } else { line });
            }
        }
        if entry.success.is_none() {
            text.push_line("");
            text.push_line(Line::from(vec![
                " ".into(),
                SPINNER[frame % SPINNER.len()].blue(),
            ]));
        }
    }
    Paragraph::new(text).wrap(Wrap { trim: false })
}

fn panel_block() -> Block<'static> {
    Block::new()
        .borders(Borders::TOP)
        .border_style(BORDER_COLOR)
}

/// Help and error panels use the same wrapped paragraph
fn panel_text(panel: &Panel) -> Option<Text<'static>> {
    match panel {
        Panel::Help(groups) => Some(help_text(groups)),
        Panel::Error(text) => Some(Text::from(indented(text)).red()),
        Panel::Input(_) | Panel::Commands { .. } => None,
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
        let spans = |text, base, matches: fn(&Match, usize) -> bool| {
            str::chars(text).enumerate().map(move |(i, c)| {
                let style = if matches(m, i) { highlight } else { base };
                Span::styled(c.to_string(), style)
            })
        };
        let text = spans(&candidate.display, style, Match::matches_display);
        let detail = candidate.detail.iter().flat_map(|detail| {
            let padding = picker.detail_column - candidate.display.chars().count();
            iter::once(Span::raw(" ".repeat(padding + 2))).chain(spans(
                detail,
                style.magenta(),
                Match::matches_detail,
            ))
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
    let tasks = model.sesh.tasks().list();
    let checkouts: usize = tasks.iter().map(|task| task.repos().len()).sum();
    let fields = [
        ("session", model.session.clone()),
        ("repos", model.sesh.repos().list().len().to_string()),
        ("checkouts", checkouts.to_string()),
        ("tasks", tasks.len().to_string()),
        ("sessions", model.running.len().to_string()),
    ];
    let spans = fields
        .into_iter()
        .flat_map(|(label, value)| [format!("{label}: ").blue(), value.green(), "  ".into()]);
    Line::from_iter(iter::once("  ".light_red()).chain(spans))
}

/// The caller checks the resulting session index against the current rows.
pub(super) fn row_index(line: usize, task_count: usize) -> Option<usize> {
    match line {
        0 => None,
        n if n <= task_count => Some(n - 1),
        n if n <= task_count + 2 => None,
        _ => Some(line - 3),
    }
}

fn session_line<'a>(
    model: &'a Model,
    name: &str,
    label: Span<'static>,
) -> (Line<'static>, Option<&'a str>) {
    let current = name == model.session;
    let session = model.running.get(name);
    let dot = if current {
        "●".blue()
    } else if session.is_some() {
        "●".light_green()
    } else {
        "○".into()
    };
    let label = if current { label.bold() } else { label };
    let title = session.and_then(|s| s.title.as_deref());
    let mut spans = Vec::with_capacity(if title.is_some() { 8 } else { 6 });
    spans.extend(["  ".into(), dot, " ".into(), label]);
    (Line::from(spans), title)
}

fn task_line<'a>(model: &'a Model, id: &str, id_width: usize) -> (Line<'static>, Option<&'a str>) {
    let label = Span::raw(id.to_owned());
    let padding = id_width - label.width() + 2;
    let (mut line, title) = session_line(model, id, label);
    let repos = model.task(id).repos();
    if !repos.is_empty() {
        line.spans
            .extend([" ".repeat(padding).into(), repos.join(" ").dark_gray()]);
    }
    (line, title)
}

fn repo_line<'a>(
    model: &'a Model,
    name: &str,
    checkouts: usize,
) -> (Line<'static>, Option<&'a str>) {
    let label = tilde(model.repo(name).path(), &model.home).light_blue();
    let (mut line, title) = session_line(model, name, label);
    if checkouts > 0 {
        line.spans.push(format!(" ({checkouts})").dark_gray());
    }
    (line, title)
}

fn lines(model: &Model, task_count: usize) -> Vec<Line<'static>> {
    let (tasks, repos) = model.rows.split_at(task_count);
    let id_width = tasks
        .iter()
        .map(|row| Span::raw(row.session()).width())
        .max()
        .unwrap_or(0);
    let mut lines = Vec::with_capacity(model.rows.len() + 3);
    let mut titles = Vec::new();
    for (heading, rows) in [("Tasks", tasks), ("Repos", repos)] {
        if !lines.is_empty() {
            lines.push(Line::default());
        }
        lines.push(Line::from(heading.yellow()));
        let mut width = 0;
        for row in rows {
            let (line, title) = match row {
                Row::Task(id) => task_line(model, id, id_width),
                Row::Default { name, checkouts } => repo_line(model, name, *checkouts),
            };
            let len = line.width();
            width = width.max(len);
            if let Some(title) = title {
                titles.push((lines.len(), len, title));
            }
            lines.push(line);
        }
        for (index, len, title) in titles.drain(..) {
            let padding = width - len + 2;
            lines[index]
                .spans
                .extend([" ".repeat(padding).into(), title.to_owned().magenta()]);
        }
    }
    lines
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

    #[test]
    fn returning_to_the_first_repo_reveals_the_empty_tasks_section() {
        let mut screen = Screen {
            header: Line::default(),
            list: List::new(["Tasks", "", "Repos", "first", "second"])
                .highlight_style(Style::new().bold()),
            selected: Some(1),
            task_count: 0,
            selection_color: Color::Reset,
        };
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(12, 6)).unwrap();
        let mut offset = 0;
        terminal
            .draw(|frame| {
                screen.draw(frame, &mut offset, None);
            })
            .unwrap();
        assert_eq!(row_index(offset + 3, 0), Some(1));

        screen.selected = Some(0);
        let frame = terminal
            .draw(|frame| {
                screen.draw(frame, &mut offset, None);
            })
            .unwrap();
        assert_eq!(frame.buffer[(0, 2)].symbol(), "T");
        assert!(frame.buffer[(0, 5)].modifier.contains(Modifier::BOLD));
        assert_eq!(offset, 0);
        assert_eq!([0, 1, 2].map(|line| row_index(line, 0)), [None; 3]);
    }

    #[test]
    fn wrapped_output_follows_the_latest_text_and_pages_back_to_earlier_commands() {
        let screen = Screen {
            header: Line::default(),
            list: List::default(),
            selected: None,
            task_count: 0,
            selection_color: Color::Reset,
        };
        let entries = [
            Entry {
                command: "jj workspace update-stale".into(),
                output: "Nothing to do".into(),
                success: Some(true),
            },
            Entry {
                command: "jj workspace add".into(),
                output: format!("{}latest", "progress ".repeat(30)),
                success: None,
            },
        ];
        let mut terminal =
            ratatui::Terminal::new(ratatui::backend::TestBackend::new(28, 13)).unwrap();
        let mut render = |scroll: &mut Scroll| -> String {
            let frame = terminal
                .draw(|frame| {
                    screen.draw_commands(frame, &mut 0, &entries, scroll);
                })
                .unwrap();
            frame
                .buffer
                .content
                .iter()
                .map(|cell| cell.symbol())
                .collect()
        };
        let mut scroll = Scroll::default();
        let visible = render(&mut scroll);
        assert!(visible.contains("latest"));
        assert!(visible.contains(SPINNER[0]));
        scroll.page(true);
        scroll.page(true);
        assert!(render(&mut scroll).contains("❯ jj workspace update-stale"));
    }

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
    fn splits_oversized_word_starting_on_a_fresh_row() {
        assert_eq!(
            render("URL", "https://example.com/foo", None, 11),
            vec![" URL: ", " https://ex", " ample.com/", " foo[ ]"],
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
}
