use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Padding, Paragraph, Row, Table, Wrap},
};
use unicode_width::UnicodeWidthStr;

use crate::{
    action::Action,
    app::{App, ConnectionState, FinderItem, FinderKind, Focus, InspectorSection, Mode, QueryTab},
};

pub fn mouse_action(column: u16, row: u16, width: u16, height: u16, app: &App) -> Action {
    if app.close_tab_dialog.is_some() {
        let area = close_dialog_area(Rect::new(0, 0, width, height));
        let (cancel, confirm) = close_dialog_buttons(area);
        if contains(confirm, column, row) {
            return Action::ConfirmCloseQueryTab;
        }
        if contains(cancel, column, row) {
            return Action::OverlayCancel;
        }
        return Action::Noop;
    }
    if app.overlay_active() {
        return Action::Noop;
    }
    let frame_area = Rect::new(0, 0, width, height);
    let outer = Layout::vertical([
        Constraint::Length(3),
        Constraint::Min(8),
        Constraint::Length(1),
    ])
    .split(frame_area);
    let content =
        Layout::vertical([Constraint::Percentage(58), Constraint::Percentage(42)]).split(outer[1]);
    let top = Layout::horizontal(if app.explorer_visible {
        [Constraint::Percentage(30), Constraint::Percentage(70)]
    } else {
        [Constraint::Length(0), Constraint::Percentage(100)]
    })
    .split(content[0]);
    let tabs_area = editor_areas(top[1]).0;
    if row == tabs_area.y && column >= tabs_area.x && column < tabs_area.right() {
        let mut start = tabs_area.x;
        for (index, tab) in app.query_tabs.iter().enumerate() {
            let label = query_tab_label(app, index, tab);
            let end = start.saturating_add(label.chars().count() as u16);
            if column >= start && column < end {
                return Action::FocusQueryTab(index);
            }
            start = end.saturating_add(1);
        }
        return Action::FocusEditor;
    }
    if row >= top[0].y && row < top[0].bottom() {
        if column >= top[0].x && column < top[0].right() {
            if row > top[0].y {
                let visible_height = top[0].height.saturating_sub(2) as usize;
                let scroll = app
                    .explorer_selection
                    .saturating_sub(visible_height.saturating_sub(1));
                Action::ClickExplorerNode(scroll + row.saturating_sub(top[0].y + 1) as usize)
            } else {
                Action::FocusExplorer
            }
        } else {
            Action::FocusEditor
        }
    } else if row >= content[1].y {
        Action::FocusResults
    } else {
        Action::Noop
    }
}

fn theme() -> &'static crate::theme::Theme {
    crate::theme::current()
}

/// Blanks an area for a popup, in the theme's own background.
fn clear(frame: &mut Frame, area: Rect) {
    frame.render_widget(Clear, area);
    frame.render_widget(Block::default().style(base_style()), area);
}

/// The theme's text and background; the terminal's own when the theme has none.
fn base_style() -> Style {
    let theme = theme();
    let style = Style::default().fg(theme.fg);
    match theme.bg {
        Some(bg) => style.bg(bg),
        None => style,
    }
}

pub fn draw(frame: &mut Frame, app: &App) {
    frame.render_widget(Block::default().style(base_style()), frame.area());
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Length(1),
        ])
        .split(frame.area());

    frame.render_widget(
        Paragraph::new(connection_header(app)).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(if remote_and_writable(app) {
                    Style::default().fg(theme().red)
                } else {
                    Style::default()
                })
                .title_bottom(
                    app.latest_release
                        .as_ref()
                        .map(|latest| {
                            Line::from(vec![
                                Span::styled(
                                    format!(" ↑ Mantra {latest} is available · run "),
                                    Style::default().fg(theme().yellow),
                                ),
                                Span::styled(
                                    "mantra update ",
                                    Style::default()
                                        .fg(theme().yellow)
                                        .add_modifier(Modifier::BOLD),
                                ),
                            ])
                            .right_aligned()
                        })
                        .unwrap_or_default(),
                ),
        ),
        outer[0],
    );

    let content = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(outer[1]);
    let top = Layout::default()
        .direction(Direction::Horizontal)
        .constraints(if app.explorer_visible {
            [Constraint::Percentage(30), Constraint::Percentage(70)]
        } else {
            [Constraint::Length(0), Constraint::Percentage(100)]
        })
        .split(content[0]);

    if app.explorer_visible {
        draw_explorer(frame, top[0], app);
    }
    draw_editor(frame, top[1], app);
    draw_results(frame, content[1], app);
    draw_status(frame, outer[2], app);
    draw_completion(frame, top[1], app);
    draw_which_key(frame, app);
    if app.finder.is_some() {
        draw_finder(frame, app);
    }
    if app.save_dialog.is_some() {
        draw_save_dialog(frame, app);
    }
    if app.close_tab_dialog.is_some() {
        draw_close_tab_dialog(frame, app);
    }
    if app.confirmation_dialog.is_some() {
        draw_confirmation_dialog(frame, app);
    }
    if app.password_prompt.is_some() {
        draw_password_prompt(frame, app);
    }
    if app.cell_viewer.is_some() {
        draw_cell_viewer(frame, app);
    }
    if app.help_visible {
        draw_help(frame, app);
    }
}

/// A non-local server with writes enabled: the header turns red as a constant reminder.
fn remote_and_writable(app: &App) -> bool {
    app.connection == ConnectionState::Connected
        && !app.read_only
        && app.server.as_ref().is_some_and(|server| !server.local)
}

/// Header line: product, database, endpoint, server version, encryption, and locality.
fn connection_header(app: &App) -> Line<'static> {
    let mut spans = vec![Span::styled(
        " MANTRA ",
        Style::default().add_modifier(Modifier::BOLD),
    )];
    let dim = Style::default().fg(theme().dark_gray);
    if let Some(reconnect) = app.reconnect {
        let detail = if app.connection == ConnectionState::Connecting {
            format!(" ◌ reconnecting… attempt {}", reconnect.attempt)
        } else {
            let wait = reconnect
                .at
                .saturating_duration_since(std::time::Instant::now())
                .as_secs()
                + 1;
            format!(
                " ◌ connection lost · retrying in {wait}s (attempt {}) · Space c now",
                reconnect.attempt
            )
        };
        spans.push(Span::styled(
            detail,
            Style::default()
                .fg(theme().yellow)
                .add_modifier(Modifier::BOLD),
        ));
        if let Some(name) = &app.database_name {
            spans.push(Span::styled(format!("  {name}"), dim));
        }
        return Line::from(spans);
    }
    match (app.connection, &app.server) {
        (ConnectionState::Connecting, _) => {
            spans.push(Span::styled(
                " ◌ connecting…",
                Style::default().fg(theme().yellow),
            ));
        }
        (ConnectionState::Connected, Some(server)) => {
            spans.push(Span::styled(" ● ", Style::default().fg(theme().green)));
            spans.push(Span::styled(
                app.database_name.clone().unwrap_or_default(),
                Style::default().add_modifier(Modifier::BOLD),
            ));
            spans.push(Span::styled(format!("  {}", server.endpoint), dim));
            if !server.version.is_empty() {
                spans.push(Span::styled(
                    format!("  PostgreSQL {}", server.version),
                    dim,
                ));
            }
            spans.push(if server.encrypted {
                Span::styled("  TLS", Style::default().fg(theme().green))
            } else if server.local {
                Span::styled("  no TLS", dim)
            } else {
                Span::styled("  UNENCRYPTED", Style::default().fg(theme().yellow))
            });
            if app.read_only {
                spans.push(Span::styled(
                    "  READ-ONLY",
                    Style::default()
                        .fg(theme().green)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            if !server.local {
                spans.push(Span::styled(
                    "  REMOTE",
                    Style::default()
                        .fg(theme().magenta)
                        .add_modifier(Modifier::BOLD),
                ));
                if !app.read_only {
                    spans.push(Span::styled(
                        "  WRITES ALLOWED",
                        Style::default()
                            .fg(theme().white)
                            .bg(theme().red)
                            .add_modifier(Modifier::BOLD),
                    ));
                }
            }
        }
        (ConnectionState::Connected, None) => {
            spans.push(Span::styled(" ● ", Style::default().fg(theme().green)));
            spans.push(Span::raw(app.database_name.clone().unwrap_or_default()));
        }
        (ConnectionState::Disconnected, _) if app.server.is_some() || app.error.is_some() => {
            spans.push(Span::styled(
                " ● disconnected  ·  Space c reconnect",
                Style::default().fg(theme().red),
            ));
        }
        (ConnectionState::Disconnected, _) => {
            spans.push(Span::styled(" ○ not connected", dim));
        }
    }
    Line::from(spans)
}

fn draw_explorer(frame: &mut Frame, area: Rect, app: &App) {
    let text = match app.connection {
        ConnectionState::Disconnected if app.catalog.schemas.is_empty() => vec![
            Line::from(" Not connected"),
            Line::from(""),
            Line::styled(" Space C  connect", Style::default().fg(theme().dark_gray)),
            Line::styled(" ?        help", Style::default().fg(theme().dark_gray)),
        ],
        ConnectionState::Connecting if app.catalog.schemas.is_empty() => {
            vec![Line::from(" Connecting…")]
        }
        _ => app
            .explorer_entries()
            .iter()
            .enumerate()
            .map(|(index, entry)| {
                let marker = if entry.expandable {
                    if entry.open { "▼" } else { "▶" }
                } else {
                    "•"
                };
                let style = if app.focus == Focus::Explorer && index == app.explorer_selection {
                    Style::default()
                        .fg(theme().black)
                        .bg(theme().yellow)
                        .add_modifier(Modifier::BOLD)
                } else if entry.depth == 2 {
                    Style::default().fg(theme().cyan)
                } else {
                    Style::default()
                };
                Line::styled(
                    format!(" {}{marker} {} ", "  ".repeat(entry.depth), entry.label),
                    style,
                )
            })
            .collect(),
    };
    let visible_height = area.height.saturating_sub(2) as usize;
    let scroll = app
        .explorer_selection
        .saturating_sub(visible_height.saturating_sub(1)) as u16;
    frame.render_widget(
        Paragraph::new(text)
            .scroll((scroll, 0))
            .block(panel_block("Explorer", app.focus == Focus::Explorer)),
        area,
    );
}

fn draw_editor(frame: &mut Frame, area: Rect, app: &App) {
    let before = &app.query[..app.cursor];
    let cursor_line = before.bytes().filter(|byte| *byte == b'\n').count() + 1;
    let cursor_column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count()
        + 1;
    frame.render_widget(
        panel_block(
            &format!(
                "SQL  {}  Ln {cursor_line}, Col {cursor_column}",
                app.mode_label()
            ),
            app.focus == Focus::Editor,
        ),
        area,
    );
    let (tabs_area, sql_area) = editor_areas(area);
    let tabs = app
        .query_tabs
        .iter()
        .enumerate()
        .flat_map(|(index, tab)| {
            let active = index == app.active_query_tab;
            let label = query_tab_label(app, index, tab);
            let style = if active {
                Style::default()
                    .fg(theme().black)
                    .bg(theme().yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme().light_blue)
            };
            [Span::styled(label, style), Span::raw(" ")]
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(Line::from(tabs)), tabs_area);
    let mut highlighted = crate::sql::highlight::lines(&app.query);
    if app.mode == Mode::Visual
        && let Some(range) = app.visual_selection_range()
    {
        patch_range(
            &mut highlighted,
            range,
            Style::default()
                .bg(theme().blue)
                .add_modifier(Modifier::BOLD),
        );
    } else if let Some((open, close)) = matching_bracket(&app.query, app.cursor) {
        let style = Style::default()
            .fg(theme().yellow)
            .bg(theme().highlight)
            .add_modifier(Modifier::BOLD);
        for position in [open, close] {
            patch_range(&mut highlighted, position..position + 1, style);
        }
    }
    let line_count = highlighted.len().max(1);
    let gutter_width = line_count.to_string().len().max(2);
    let visible_height = sql_area.height.max(1) as usize;
    let scroll = cursor_line
        .saturating_sub(visible_height)
        .min(line_count.saturating_sub(visible_height));
    // The statement Space r runs is marked in the gutter when the buffer holds several.
    let statement_lines = crate::sql::statement::all(&app.query)
        .filter(|statements| statements.len() > 1)
        .map(|_| {
            let statement = crate::sql::statement::current(&app.query, app.cursor);
            let start = (statement.as_ptr() as usize).saturating_sub(app.query.as_ptr() as usize);
            let trimmed = statement.trim();
            let first = start + (statement.len() - statement.trim_start().len());
            let line_of =
                |byte: usize| app.query[..byte.min(app.query.len())].matches('\n').count() + 1;
            line_of(first)..=line_of(first + trimmed.len())
        });
    let gutter_columns = gutter_width as u16 + 3;
    let [gutter_area, text_area] =
        Layout::horizontal([Constraint::Length(gutter_columns), Constraint::Min(1)])
            .areas(sql_area);
    // Long lines scroll sideways so the cursor never leaves the screen.
    let cursor_x = UnicodeWidthStr::width(before.rsplit('\n').next().unwrap_or_default());
    let text_width = usize::from(text_area.width.max(1));
    let horizontal = cursor_x.saturating_sub(text_width - 1);
    let line_style = |line_number: usize| {
        if line_number == cursor_line {
            Style::default().bg(theme().surface)
        } else {
            Style::default()
        }
    };
    let gutter = (scroll..(scroll + visible_height).min(line_count))
        .map(|index| {
            let line_number = index + 1;
            let number_style = if line_number == cursor_line {
                Style::default()
                    .fg(theme().yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(theme().dark_gray)
            };
            let marker = if statement_lines
                .as_ref()
                .is_some_and(|lines| lines.contains(&line_number))
            {
                Span::styled("▎ ", Style::default().fg(theme().cyan))
            } else {
                Span::styled("│ ", Style::default().fg(theme().dark_gray))
            };
            Line::from(vec![
                Span::styled(format!("{line_number:>gutter_width$} "), number_style),
                marker,
            ])
            .style(line_style(line_number))
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(gutter), gutter_area);
    let visible = highlighted
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(visible_height)
        .map(|(index, line)| line.style(line_style(index + 1)))
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(visible).scroll((0, horizontal as u16)),
        text_area,
    );
    if horizontal > 0 {
        // A marker on the left edge shows the view is scrolled sideways.
        frame.render_widget(
            Paragraph::new(Span::styled("‹", Style::default().fg(theme().cyan))),
            Rect::new(gutter_area.right() - 1, gutter_area.y, 1, 1),
        );
    }
    if app.focus == Focus::Editor && !app.help_visible && !app.overlay_active() {
        frame.set_cursor_position(editor_cursor(app, sql_area));
    }
}

/// Where the editor's cursor is on screen, given the editor's text area (gutter included).
/// The editor and the completion popup both use it, so they always agree.
fn editor_cursor(app: &App, sql_area: Rect) -> (u16, u16) {
    let before = &app.query[..app.cursor];
    let cursor_line = before.matches('\n').count() + 1;
    let line_count = app.query.matches('\n').count() + 1;
    let gutter_columns = line_count.to_string().len().max(2) as u16 + 3;
    let visible_height = sql_area.height.max(1) as usize;
    let scroll = cursor_line
        .saturating_sub(visible_height)
        .min(line_count.saturating_sub(visible_height));
    let text_width = usize::from(sql_area.width.saturating_sub(gutter_columns).max(1));
    let cursor_x = UnicodeWidthStr::width(before.rsplit('\n').next().unwrap_or_default());
    let horizontal = cursor_x.saturating_sub(text_width - 1);
    let x = (sql_area.x + gutter_columns)
        .saturating_add((cursor_x - horizontal) as u16)
        .min(sql_area.right().saturating_sub(1));
    let y = sql_area
        .y
        .saturating_add((cursor_line - 1).saturating_sub(scroll) as u16)
        .min(sql_area.bottom().saturating_sub(1));
    (x, y)
}

/// The bracket at or just before the cursor and its partner, as byte offsets.
fn matching_bracket(text: &str, cursor: usize) -> Option<(usize, usize)> {
    let at = |position: usize| text[position..].chars().next();
    let position = [Some(cursor), cursor.checked_sub(1)]
        .into_iter()
        .flatten()
        .find(|position| {
            text.is_char_boundary(*position) && matches!(at(*position), Some('(' | ')' | '[' | ']'))
        })?;
    let bracket = at(position)?;
    let (open, close, forward) = match bracket {
        '(' => ('(', ')', true),
        '[' => ('[', ']', true),
        ')' => ('(', ')', false),
        _ => ('[', ']', false),
    };
    let mut depth = 0usize;
    if forward {
        for (offset, character) in text[position..].char_indices() {
            if character == open {
                depth += 1;
            } else if character == close {
                depth -= 1;
                if depth == 0 {
                    return Some((position, position + offset));
                }
            }
        }
    } else {
        for (index, character) in text[..=position].char_indices().rev() {
            if character == close {
                depth += 1;
            } else if character == open {
                depth -= 1;
                if depth == 0 {
                    return Some((index, position));
                }
            }
        }
    }
    None
}

fn query_tab_label(app: &App, index: usize, tab: &QueryTab) -> String {
    let query = if index == app.active_query_tab {
        app.query.as_str()
    } else {
        tab.query.as_str()
    };
    // An untouched table preview is named after its table and is not an unsaved change.
    if let Some(preview) = tab
        .preview_of
        .as_deref()
        .filter(|preview| *preview == query)
    {
        let table = preview
            .lines()
            .nth(1)
            .and_then(|line| line.strip_prefix("FROM "))
            .and_then(|from| from.rsplit_once('.'))
            .map_or("preview", |(_, table)| table.trim_matches('"'));
        return format!(" {table} · preview ");
    }
    let name = tab
        .name
        .as_deref()
        .map_or_else(|| format!("scratch-{}", index + 1), str::to_owned);
    let modified = if index == app.active_query_tab {
        app.active_query_is_modified()
    } else {
        tab.is_modified()
    };
    format!(" {name}{} ", if modified { " ●" } else { "" })
}

fn editor_areas(area: Rect) -> (Rect, Rect) {
    let inner = area.inner(Margin {
        horizontal: 1,
        vertical: 1,
    });
    let sections = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Min(1),
    ])
    .split(inner);
    (sections[0], sections[2])
}

/// Patches `style` onto the characters in the byte `range` of the highlighted buffer.
fn patch_range(lines: &mut [Line<'static>], range: std::ops::Range<usize>, style: Style) {
    let mut byte_index = 0;
    for line in lines {
        let line_length = line
            .spans
            .iter()
            .map(|span| span.content.len())
            .sum::<usize>();
        if byte_index + line_length < range.start || byte_index >= range.end {
            byte_index += line_length + 1;
            continue;
        }
        let mut rendered = Vec::new();
        for span in std::mem::take(&mut line.spans) {
            for character in span.content.chars() {
                rendered.push(Span::styled(
                    character.to_string(),
                    if range.contains(&byte_index) {
                        span.style.patch(style)
                    } else {
                        span.style
                    },
                ));
                byte_index += character.len_utf8();
            }
        }
        line.spans = rendered;
        byte_index += 1;
    }
}

fn draw_results(frame: &mut Frame, area: Rect, app: &App) {
    if app.inspector_loading {
        frame.render_widget(
            Paragraph::new("Loading table metadata…")
                .block(panel_block("Table Inspector", app.focus == Focus::Results)),
            area,
        );
        return;
    }
    if app.inspector.is_some() {
        draw_table_inspector(frame, area, app);
        return;
    }
    let position = app.result.as_ref().map_or_else(String::new, |result| {
        if app.result_report.is_some() {
            return "  ·  query plan report (text, not rows)  ·  Enter opens  ·  y copies all"
                .into();
        }
        if result.columns.is_empty() {
            return String::new();
        }
        let filtered = if app.result_filter.is_empty() {
            String::new()
        } else {
            format!(
                "  ·  {} of {} match",
                result.rows.len(),
                app.result_total_rows
            )
        };
        format!(
            "  row {}/{}  col {}/{}{filtered}",
            app.result_row.saturating_add(1).min(result.rows.len()),
            result.rows.len(),
            app.result_column
                .saturating_add(1)
                .min(result.columns.len()),
            result.columns.len()
        )
    });
    let block = panel_block(&format!("Results{position}"), app.focus == Focus::Results);
    if let Some(error) = &app.error {
        let mut lines = Vec::new();
        let (message, hint) = error
            .split_once(" — ")
            .map_or((error.as_str(), None), |(message, hint)| {
                (message, Some(hint))
            });
        let mut message_lines = message.lines();
        lines.extend(
            message_lines
                .next()
                .map(|first| Line::styled(first.to_owned(), Style::default().fg(theme().red))),
        );
        // Following lines carry the error position: a source line and a caret.
        lines.extend(message_lines.map(|line| {
            Line::styled(
                line.to_owned(),
                if line.trim() == "^" || line.trim_start().starts_with('^') {
                    Style::default()
                        .fg(theme().red)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme().gray)
                },
            )
        }));
        if let Some(hint) = hint {
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled(
                    "Hint ",
                    Style::default()
                        .fg(theme().yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(hint.to_owned(), Style::default().fg(theme().yellow)),
            ]));
        }
        frame.render_widget(
            Paragraph::new(lines)
                .wrap(Wrap { trim: false })
                .block(block),
            area,
        );
    } else if app.query_running {
        frame.render_widget(
            Paragraph::new(vec![
                Line::from("Running…"),
                Line::styled(
                    "Ctrl-C cancels the query",
                    Style::default().fg(theme().dark_gray),
                ),
            ])
            .block(block),
            area,
        );
    } else if let Some(result) = &app.result {
        // Reserve the last line for the filter prompt while filtering.
        let filtering = app.result_filter_editing || !app.result_filter.is_empty();
        let area = if filtering && area.height > 4 {
            // The row below the shrunken results panel.
            let filter_area = Rect::new(area.x, area.bottom() - 1, area.width, 1);
            let mut spans = vec![
                Span::styled(" / ", Style::default().fg(theme().black).bg(theme().yellow)),
                Span::raw(format!(" {}", app.result_filter)),
            ];
            spans.push(Span::styled(
                if app.result_filter_editing {
                    "   Enter keep  •  Esc clear"
                } else {
                    "   / edit  •  Esc clear"
                },
                Style::default().fg(theme().dark_gray),
            ));
            frame.render_widget(Paragraph::new(Line::from(spans)), filter_area);
            if app.result_filter_editing {
                frame.set_cursor_position((
                    filter_area.x + 4 + app.result_filter.chars().count() as u16,
                    filter_area.y,
                ));
            }
            Rect::new(area.x, area.y, area.width, area.height - 1)
        } else {
            area
        };
        if !result.columns.is_empty() && result.rows.is_empty() && app.result_total_rows > 0 {
            frame.render_widget(
                Paragraph::new(format!("No rows match “{}”", app.result_filter))
                    .style(Style::default().fg(theme().dark_gray))
                    .block(block.padding(Padding::uniform(1))),
                area,
            );
            return;
        }
        if result.columns.is_empty() || result.rows.is_empty() {
            let message = result
                .command_status
                .as_deref()
                .unwrap_or("Query returned 0 rows");
            frame.render_widget(
                Paragraph::new(format!(
                    "{message}\nCompleted in {}ms",
                    result.elapsed.as_millis()
                ))
                .style(Style::default().fg(theme().green))
                .block(block.padding(Padding::uniform(1))),
                area,
            );
            return;
        }
        // Widths come from a sample so a 10,000-row result does not rescan every frame;
        // a single-column result (EXPLAIN plans, long text) gets the full width.
        let column_width = |column: usize| {
            let content_width = result
                .rows
                .iter()
                .take(500)
                .filter_map(|row| row.get(column))
                .map(|value| crate::results::on_screen(value).chars().count())
                .max()
                .unwrap_or(0);
            let limit = if result.columns.len() == 1 {
                usize::from(area.width).saturating_sub(10).max(24)
            } else {
                40
            };
            result.columns[column]
                .chars()
                .count()
                .saturating_add(2)
                .max(content_width)
                .clamp(6, limit)
                + 2
        };
        let start_column = app.result_column.saturating_sub(1);
        // The first column (usually the id) stays visible while scrolling right.
        let mut visible_columns = Vec::new();
        let mut column_widths = Vec::new();
        let mut used = 0;
        if start_column > 0 {
            used += column_width(0);
            visible_columns.push(0);
            column_widths.push(column_width(0));
        }
        let available = area.width.saturating_sub(7) as usize;
        let mut end_column = start_column;
        while end_column < result.columns.len() {
            let mut width = column_width(end_column);
            // Each column also takes the table's 2-character gap before it.
            let left = available.saturating_sub(used + 2 * (visible_columns.len() + 1));
            if width > left && end_column > start_column {
                // Show the next column cut short rather than leave the rest of the row empty.
                if left < 12 {
                    break;
                }
                width = left;
            }
            used += width;
            visible_columns.push(end_column);
            column_widths.push(width);
            end_column += 1;
            if used + 2 * visible_columns.len() >= available {
                break;
            }
        }
        let mut widths = vec![Constraint::Length(5)];
        widths.extend(
            column_widths
                .iter()
                .map(|width| Constraint::Length(*width as u16)),
        );
        let hidden_left = start_column.saturating_sub(1);
        let hidden_right = result.columns.len() - end_column;
        let scroll_hint = match (hidden_left, hidden_right) {
            (0, 0) => String::new(),
            (left, 0) => format!("  ◀ {left} more"),
            (0, right) => format!("  {right} more ▶"),
            (left, right) => format!("  ◀ {left} · {right} more ▶"),
        };
        // Numbers line up on the right, as in psql: a column counts when every sampled value is one.
        let numeric: Vec<bool> = visible_columns
            .iter()
            .map(|&column| {
                let mut values = result
                    .rows
                    .iter()
                    .take(500)
                    .filter_map(|row| row.get(column))
                    .filter(|value| value.as_str() != crate::results::NULL)
                    .peekable();
                values.peek().is_some() && values.all(|value| crate::results::is_number(value))
            })
            .collect();
        let block = panel_block(
            &format!("Results{position}{scroll_hint}"),
            app.focus == Focus::Results,
        );
        let header = Row::new(std::iter::once(Cell::from("#")).chain(
            visible_columns.iter().enumerate().map(|(index, &column)| {
                let value = &result.columns[column];
                let arrow = match app.result_sort {
                    Some((sorted, crate::results::SortDirection::Ascending))
                        if sorted == column =>
                    {
                        " ▲"
                    }
                    Some((sorted, crate::results::SortDirection::Descending))
                        if sorted == column =>
                    {
                        " ▼"
                    }
                    _ => "",
                };
                let label = Line::from(format!("{value}{arrow}"));
                Cell::from(if numeric[index] {
                    label.right_aligned()
                } else {
                    label
                })
            }),
        ))
        .style(
            Style::default()
                .fg(theme().black)
                .bg(theme().cyan)
                .add_modifier(Modifier::BOLD),
        );
        let visible_height = area.height.saturating_sub(3) as usize;
        let start_row = app
            .result_row
            .saturating_sub(visible_height.saturating_sub(1));
        let rows = result
            .rows
            .iter()
            .enumerate()
            .skip(start_row)
            .take(visible_height)
            .map(|(row_index, row)| {
                let number = Cell::from((row_index + 1).to_string())
                    .style(Style::default().fg(theme().dark_gray));
                let cells =
                    visible_columns
                        .iter()
                        .enumerate()
                        .filter_map(|(index, &column_index)| {
                            let value = row.get(column_index)?;
                            Some({
                                let style = if row_index == app.result_row
                                    && column_index == app.result_column
                                {
                                    Style::default()
                                        .fg(theme().black)
                                        .bg(theme().yellow)
                                        .add_modifier(Modifier::BOLD)
                                } else if row_index == app.result_row {
                                    Style::default().bg(theme().highlight)
                                } else if value == crate::results::NULL {
                                    Style::default()
                                        .fg(theme().dark_gray)
                                        .add_modifier(Modifier::ITALIC)
                                } else {
                                    Style::default()
                                };
                                let text = Line::from(crate::results::on_screen(value));
                                Cell::from(if numeric[index] {
                                    text.right_aligned()
                                } else {
                                    text
                                })
                                .style(style)
                            })
                        });
                Row::new(std::iter::once(number).chain(cells))
            });
        frame.render_widget(
            Table::new(rows, widths)
                .header(header)
                .block(block)
                .column_spacing(2),
            area,
        );
    } else {
        frame.render_widget(
            Paragraph::new(if app.keymap == crate::app::Keymap::Standard {
                "No results yet  ·  Press F5 (or Ctrl-Enter) to run SQL"
            } else {
                "No results yet  ·  Press Space then r (or F5) to run SQL"
            })
            .style(Style::default().fg(theme().dark_gray))
            .block(block),
            area,
        );
    }
}

fn draw_table_inspector(frame: &mut Frame, area: Rect, app: &App) {
    let details = app.inspector.as_ref().expect("inspector checked by caller");
    let title = format!("Table Inspector  {}.{}", details.schema, details.name);
    frame.render_widget(panel_block(&title, app.focus == Focus::Results), area);
    let inner = area.inner(Margin {
        horizontal: 1,
        vertical: 1,
    });
    let sections = Layout::vertical([Constraint::Length(2), Constraint::Min(1)]).split(inner);
    let tabs = [
        (InspectorSection::Overview, " Overview "),
        (InspectorSection::Columns, " Columns "),
        (InspectorSection::Constraints, " Constraints "),
        (InspectorSection::Indexes, " Indexes "),
    ];
    let tab_line = Line::from(
        tabs.into_iter()
            .flat_map(|(section, label)| {
                let style = if app.inspector_section == section {
                    Style::default()
                        .fg(theme().black)
                        .bg(theme().yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(theme().cyan)
                };
                [Span::styled(label, style), Span::raw(" ")]
            })
            .collect::<Vec<_>>(),
    );
    frame.render_widget(
        Paragraph::new(tab_line).block(
            Block::default()
                .title(" [ / ] switch · Esc close · p preview · yy schema · ya AI prompt "),
        ),
        sections[0],
    );

    match app.inspector_section {
        InspectorSection::Overview => {
            let overview = vec![
                Line::from(vec![
                    Span::styled("Qualified name  ", Style::default().fg(theme().dark_gray)),
                    Span::styled(
                        format!("{}.{}", details.schema, details.name),
                        Style::default()
                            .fg(theme().yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(""),
                metric_line(
                    "Estimated rows",
                    if details.estimated_rows < 0 {
                        "not analyzed".into()
                    } else {
                        details.estimated_rows.to_string()
                    },
                ),
                metric_line("Columns", details.columns.len().to_string()),
                metric_line("Constraints", details.constraints.len().to_string()),
                metric_line("Indexes", details.indexes.len().to_string()),
                Line::from(""),
                metric_line("Table size", details.table_size.clone()),
                metric_line("Index size", details.indexes_size.clone()),
                metric_line("Total size", details.total_size.clone()),
            ];
            frame.render_widget(
                Paragraph::new(overview).block(
                    Block::default()
                        .title(" PostgreSQL Storage ")
                        .borders(Borders::ALL)
                        .border_style(Style::default().fg(theme().dark_gray))
                        .padding(Padding::uniform(1)),
                ),
                sections[1],
            );
        }
        InspectorSection::Columns => {
            let header = Row::new(["#", "Column", "Type", "Null", "Key", "Default", "Comment"])
                .style(
                    Style::default()
                        .fg(theme().black)
                        .bg(theme().cyan)
                        .add_modifier(Modifier::BOLD),
                );
            let rows = details.columns.iter().enumerate().map(|(index, column)| {
                Row::new([
                    (index + 1).to_string(),
                    column.name.clone(),
                    column.data_type.clone(),
                    if column.nullable {
                        "YES".into()
                    } else {
                        "NO".into()
                    },
                    column.key.clone().unwrap_or_default(),
                    column.default.clone().unwrap_or_else(|| "—".into()),
                    column.comment.clone().unwrap_or_default(),
                ])
            });
            frame.render_widget(
                Table::new(
                    rows,
                    [
                        Constraint::Length(4),
                        Constraint::Length(22),
                        Constraint::Length(22),
                        Constraint::Length(6),
                        Constraint::Length(10),
                        Constraint::Percentage(35),
                        Constraint::Percentage(25),
                    ],
                )
                .header(header)
                .column_spacing(1),
                sections[1],
            );
        }
        InspectorSection::Constraints => {
            let header = Row::new(["Type", "Name", "Definition"]).style(
                Style::default()
                    .fg(theme().black)
                    .bg(theme().cyan)
                    .add_modifier(Modifier::BOLD),
            );
            let rows = details.constraints.iter().map(|constraint| {
                Row::new([
                    constraint.kind.clone(),
                    constraint.name.clone(),
                    constraint.definition.clone(),
                ])
            });
            frame.render_widget(
                Table::new(
                    rows,
                    [
                        Constraint::Length(16),
                        Constraint::Length(28),
                        Constraint::Min(30),
                    ],
                )
                .header(header)
                .column_spacing(2),
                sections[1],
            );
        }
        InspectorSection::Indexes => {
            let header = Row::new(["Index", "PostgreSQL definition"]).style(
                Style::default()
                    .fg(theme().black)
                    .bg(theme().cyan)
                    .add_modifier(Modifier::BOLD),
            );
            let rows = details
                .indexes
                .iter()
                .map(|index| Row::new([index.name.clone(), index.definition.clone()]));
            frame.render_widget(
                Table::new(rows, [Constraint::Length(32), Constraint::Min(40)])
                    .header(header)
                    .column_spacing(2),
                sections[1],
            );
        }
    }
}

fn metric_line(label: &str, value: String) -> Line<'static> {
    Line::from(vec![
        Span::styled(
            format!("{label:<18}"),
            Style::default().fg(theme().dark_gray),
        ),
        Span::styled(value, Style::default().fg(theme().light_blue)),
    ])
}

fn draw_completion(frame: &mut Frame, editor_area: Rect, app: &App) {
    if app.mode != Mode::Insert || app.focus != Focus::Editor || app.help_visible {
        return;
    }
    let candidates = app.completion_candidates();
    if candidates.is_empty() {
        return;
    }
    let editor_area = editor_areas(editor_area).1;
    let selected_completion = app.completion_index.min(candidates.len().saturating_sub(1));
    let (cursor_x, cursor_y) = editor_cursor(app, editor_area);
    let functions = app.function_signatures();
    let details = candidates
        .iter()
        .map(|candidate| crate::sql::completion::detail(candidate, &functions))
        .collect::<Vec<_>>();
    let name_width = candidates
        .iter()
        .map(|item| item.chars().count())
        .max()
        .unwrap_or(10)
        .max(18);
    let detail_width = details
        .iter()
        .flatten()
        .map(|detail| detail.chars().count() + 2)
        .max()
        .unwrap_or(0);
    let width = ((name_width + detail_width + 4) as u16)
        .max(50)
        .min(editor_area.width);
    let height = candidates.len() as u16 + 2;
    let x = cursor_x.min(editor_area.right().saturating_sub(width));
    // Below the cursor's line, or above it when there is no room, never covering it.
    let y = if cursor_y + 1 + height <= editor_area.bottom() {
        cursor_y + 1
    } else if cursor_y >= editor_area.y + height {
        cursor_y - height
    } else {
        editor_area.bottom().saturating_sub(height)
    };
    let popup = Rect::new(x, y, width.min(editor_area.width), height);
    clear(frame, popup);
    let lines = candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            let selected = index == selected_completion;
            let style = if selected {
                Style::default().fg(theme().black).bg(theme().yellow)
            } else {
                Style::default()
            };
            let mut spans = vec![Span::styled(format!(" {candidate:<name_width$}"), style)];
            if let Some(detail) = &details[index] {
                spans.push(Span::styled(
                    format!("  {detail}"),
                    if selected {
                        style
                    } else {
                        Style::default().fg(theme().dim)
                    },
                ));
            }
            Line::from(spans)
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .title(" Completion · C-Space open · C-n/p move · Enter ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme().cyan)),
        ),
        popup,
    );
}

fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    let connection = match app.connection {
        _ if app.reconnect.is_some() => "RECONNECTING".to_owned(),
        ConnectionState::Disconnected => "DISCONNECTED".to_owned(),
        ConnectionState::Connecting => "CONNECTING".to_owned(),
        ConnectionState::Connected => app
            .database_name
            .clone()
            .unwrap_or_else(|| "CONNECTED".into()),
    };
    // A fresh message (e.g. "Copied …") wins over the result summary so it is never cut off.
    let details = app
        .result
        .as_ref()
        .filter(|_| app.status_message.is_none())
        .map(|result| {
            format!(
                " │ {} │ {}ms",
                result
                    .command_status
                    .clone()
                    .unwrap_or_else(|| match result.rows.len() {
                        1 => "1 row".to_owned(),
                        count => format!("{count} rows"),
                    }),
                app.elapsed().unwrap_or_default().as_millis()
            )
        })
        .unwrap_or_default();
    let hint = if app.key_sequence.is_some() {
        "which-key  •  Esc cancel"
    } else if app.error.is_some() && app.focus == Focus::Results {
        "y Copy PostgreSQL error"
    } else if app.result_report.is_some() && app.focus == Focus::Results {
        "Enter Open report  •  y Copy report"
    } else if app.inspector.is_some() && app.focus == Focus::Results {
        "[/] Sections  •  p Preview  •  yy Schema  •  ya AI prompt"
    } else if app.focus == Focus::Results {
        "Enter Cell  •  r Row  •  s Sort  •  / Filter  •  x Export  •  y/yy/yc Copy  •  e/dd Edit"
    } else if app.focus == Focus::Explorer {
        "Enter Open / preview rows  •  s Structure  •  : Commands  •  ? Help"
    } else if app.keymap == crate::app::Keymap::Standard {
        "F5 Run  •  Ctrl-P Commands  •  Ctrl-S Save  •  Ctrl-Z Undo  •  F1 Help"
    } else if app.mode == Mode::Insert {
        "Esc Normal  •  type to edit"
    } else if app.mode == Mode::Visual {
        "h/j/k/l Select  •  y Copy  •  d Delete  •  Esc Cancel"
    } else {
        "i Insert  •  Space r Run  •  : Commands  •  u Undo  •  ? Help"
    };
    let message = app
        .status_message
        .as_deref()
        .map_or_else(String::new, |message| format!(" │ {message}"));
    let mode = match app.keymap {
        crate::app::Keymap::Vim => format!(" VIM {} ", app.mode_label()),
        crate::app::Keymap::Standard => format!(" STANDARD {} ", app.mode_label()),
    };
    let left = format!(" {connection}{details}{message}");
    let used = mode.chars().count() + left.chars().count() + 4;
    // Narrow terminals drop the hint rather than running it into the status text.
    let hint = if used + hint.chars().count() <= area.width as usize {
        hint
    } else {
        ""
    };
    let gap = (area.width as usize)
        .saturating_sub(mode.chars().count() + left.chars().count() + hint.chars().count() + 1);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(
                mode,
                Style::default()
                    .fg(theme().black)
                    .bg(match app.mode {
                        Mode::Normal => theme().light_blue,
                        Mode::Insert => theme().green,
                        Mode::Visual => theme().magenta,
                    })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{left}{}{hint} ", " ".repeat(gap)),
                Style::default().fg(theme().gray).bg(theme().raised),
            ),
        ])),
        area,
    );
}

/// What follows `d`, `c` or `y` in the editor.
const MOTIONS: &[(&str, &str)] = &[
    ("d/c/y", "the whole line (same key again)"),
    ("w", "to the next word"),
    ("e", "to the end of the word"),
    ("b", "back a word"),
    ("iw", "the word under the cursor"),
    ("aw", "the word and its space"),
    ("$", "to the end of the line"),
    ("0", "to the start of the line"),
    ("G", "to the last line"),
    ("gg", "to the first line"),
];

fn draw_which_key(frame: &mut Frame, app: &App) {
    if app.help_visible || app.overlay_active() {
        return;
    }
    let Some(sequence) = app.key_sequence else {
        return;
    };
    let (title, bindings): (&str, &[(&str, &str)]) = match sequence {
        ' ' => (
            " Leader ",
            &[
                ("n", "new query"),
                ("r", "run statement"),
                ("R", "run buffer transaction"),
                ("x", "explain query plan"),
                ("X", "explain analyze (reads)"),
                ("t", "theme"),
                ("e", "toggle explorer"),
                ("d", "+database"),
                ("f", "+find"),
                ("b", "+buffer"),
                ("?", "help"),
            ],
        ),
        'f' => (
            " Leader › find ",
            &[
                ("f", "saved queries"),
                ("h", "history"),
                ("t", "tables"),
                ("g", "commands & settings"),
                ("s", "save as"),
            ],
        ),
        'b' => (
            " Leader › buffer ",
            &[
                ("n", "next query tab"),
                ("p", "previous query tab"),
                ("d", "close query tab"),
            ],
        ),
        'D' => (
            " Leader › database ",
            &[("v", "visualize schema"), ("h", "health check")],
        ),
        'd' if app.focus == Focus::Results => (" Delete result ", &[("d", "delete row safely")]),
        'd' => (" Delete ", MOTIONS),
        'c' => (" Change ", MOTIONS),
        'y' if app.focus == Focus::Editor => (" Yank ", MOTIONS),
        'y' if app.inspector.is_some() => (
            " Yank table ",
            &[
                ("y", "copy schema as Markdown"),
                ("a", "copy schema + AI sample prompt"),
            ],
        ),
        'y' => (" Yank result ", &[("y", "copy row as TSV")]),
        'g' => (
            " Go to ",
            &[
                ("g", "first line"),
                ("c", "then c: comment line"),
                ("t", "next tab"),
                ("T", "previous tab"),
            ],
        ),
        _ => return,
    };
    let height = bindings.len() as u16 + 2;
    let frame_area = frame.area();
    let width = 46.min(frame_area.width);
    let area = Rect::new(
        frame_area.x + frame_area.width.saturating_sub(width) / 2,
        frame_area.bottom().saturating_sub(height + 1),
        width,
        height.min(frame_area.height.saturating_sub(1)),
    );
    clear(frame, area);
    let lines = bindings
        .iter()
        .map(|(key, description)| {
            Line::from(vec![
                Span::styled(
                    format!(" {key:<4}"),
                    Style::default()
                        .fg(theme().yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(*description, Style::default().fg(theme().gray)),
            ])
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .title(title)
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme().light_blue)),
        ),
        area,
    );
}

fn draw_save_dialog(frame: &mut Frame, app: &App) {
    let Some(dialog) = &app.save_dialog else {
        return;
    };
    let area = centered_fixed(68, 8, frame.area());
    clear(frame, area);
    let block = Block::default()
        .title(if dialog.save_as {
            " Save query as "
        } else {
            " Save query "
        })
        .title_style(
            Style::default()
                .fg(theme().yellow)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme().yellow))
        .padding(Padding::uniform(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let rows = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(inner);
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("> ", Style::default().fg(theme().cyan)),
            Span::raw(&dialog.input),
        ])),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new("Stored for this database and mirrored to the project queries directory")
            .style(Style::default().fg(theme().dark_gray)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new("Enter save  •  Esc cancel").style(Style::default().fg(theme().light_blue)),
        rows[2],
    );
    frame.set_cursor_position((
        rows[0]
            .x
            .saturating_add(2 + dialog.input.chars().count() as u16),
        rows[0].y,
    ));
}

fn draw_close_tab_dialog(frame: &mut Frame, app: &App) {
    let Some(dialog) = &app.close_tab_dialog else {
        return;
    };
    let Some(tab) = app.query_tabs.get(dialog.tab_index) else {
        return;
    };
    let area = close_dialog_area(frame.area());
    clear(frame, area);
    let block = Block::default()
        .title(" Close query tab? ")
        .title_style(
            Style::default()
                .fg(theme().red)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme().red))
        .padding(Padding::uniform(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let name = tab.name.as_deref().unwrap_or("Unnamed scratch buffer");
    let warning = if tab.saved_query_id.is_some() {
        if tab.is_modified() {
            "Unsaved edits will be discarded. The saved query and .sql file will remain."
        } else {
            "Only this editor tab will close. The saved query and .sql file will remain."
        }
    } else {
        "This unnamed buffer will be discarded. No saved query or file will be deleted."
    };
    frame.render_widget(
        Paragraph::new(vec![
            Line::styled(name, Style::default().add_modifier(Modifier::BOLD)),
            Line::from(""),
            Line::styled(warning, Style::default().fg(theme().yellow)),
        ])
        .wrap(Wrap { trim: false }),
        inner,
    );
    let (cancel, confirm) = close_dialog_buttons(area);
    frame.render_widget(
        Paragraph::new(" [ Cancel ] ").style(
            Style::default()
                .fg(theme().black)
                .bg(theme().cyan)
                .add_modifier(Modifier::BOLD),
        ),
        cancel,
    );
    frame.render_widget(
        Paragraph::new(" [ Close tab ] ").style(
            Style::default()
                .fg(theme().white)
                .bg(theme().red)
                .add_modifier(Modifier::BOLD),
        ),
        confirm,
    );
}

/// Confirmation before SQL that deletes or rewrites data: a severity banner, the reasons as a
/// list, the highlighted SQL, and the two choices as buttons.
/// `16693` → `16,693`.
fn thousands(number: u64) -> String {
    let digits = number.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(digit);
    }
    out
}

fn draw_confirmation_dialog(frame: &mut Frame, app: &App) {
    use crate::app::ConfirmationKind;
    let Some(dialog) = &app.confirmation_dialog else {
        return;
    };
    let accent = if dialog.severe {
        theme().red
    } else {
        theme().yellow
    };
    let (badge, confirm) = match dialog.kind {
        ConfirmationKind::OpenDeleteSql => (" REVIEW ", " Enter  Open in a new tab "),
        _ if dialog.severe => (" DESTRUCTIVE ", " Enter  Run it anyway "),
        _ => (" WRITES DATA ", " Enter  Run it "),
    };
    const SQL_LINES: usize = 8;
    let sql_lines = dialog.sql.trim().lines().count();
    let reasons = dialog.message.lines().collect::<Vec<_>>();
    let more = usize::from(sql_lines > SQL_LINES);
    let impact_line = usize::from(dialog.estimating || dialog.impact.is_some());
    let height = (reasons.len() + sql_lines.min(SQL_LINES) + more + impact_line + 10) as u16;
    let area = centered_fixed(88, height, frame.area());
    clear(frame, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(accent))
        .title(Span::styled(
            badge,
            Style::default()
                .fg(theme().black)
                .bg(accent)
                .add_modifier(Modifier::BOLD),
        ))
        .style(Style::default().bg(theme().surface));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let mut lines = vec![
        Line::default(),
        Line::from(vec![
            Span::styled(
                "  ⚠  ",
                Style::default().fg(accent).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                dialog.title.clone(),
                Style::default()
                    .fg(theme().white)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::styled(
            app.server
                .as_ref()
                .map(|server| format!("     on {}", server.endpoint))
                .unwrap_or_default(),
            Style::default().fg(theme().dim),
        ),
        Line::default(),
    ];
    for reason in &reasons {
        let (bullet, style) =
            if reason.starts_with("The buffer runs") || reason.starts_with("Mantra found") {
                ("     ", Style::default().fg(theme().dim))
            } else {
                ("  •  ", Style::default().fg(theme().fg))
            };
        lines.push(Line::from(vec![
            Span::styled(bullet, Style::default().fg(accent)),
            Span::styled((*reason).to_owned(), style),
        ]));
    }
    let impact = match &dialog.impact {
        _ if dialog.estimating => Some((
            "  …  ",
            "Estimating how many rows this changes".to_owned(),
            theme().dim,
        )),
        Some(Ok((0, true))) => Some((
            "  ✗  ",
            "No rows match the WHERE clause · nothing will change".to_owned(),
            theme().red,
        )),
        Some(Ok((rows, exact))) => Some((
            if *exact { "  ●  " } else { "  ≈  " },
            format!(
                "{}{} {} will change{}",
                if *exact { "" } else { "About " },
                thousands(*rows),
                if *rows == 1 { "row" } else { "rows" },
                if *exact { "" } else { " (planner estimate)" }
            ),
            accent,
        )),
        Some(Err(error)) => Some(("  ✗  ", format!("This will fail: {error}"), theme().red)),
        None => None,
    };
    if let Some((mark, text, color)) = impact {
        lines.push(Line::from(vec![
            Span::styled(
                mark,
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                text,
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            ),
        ]));
    }
    lines.push(Line::default());
    let gutter = Span::styled("  ▎ ", Style::default().fg(accent));
    for line in crate::sql::highlight::lines(dialog.sql.trim())
        .into_iter()
        .take(SQL_LINES)
    {
        let mut spans = vec![gutter.clone()];
        spans.extend(line.spans);
        lines.push(Line::from(spans));
    }
    if sql_lines > SQL_LINES {
        lines.push(Line::from(vec![
            gutter.clone(),
            Span::styled(
                format!("… {} more lines", sql_lines - SQL_LINES),
                Style::default().fg(theme().dim),
            ),
        ]));
    }
    frame.render_widget(Paragraph::new(lines), inner);

    // Buttons on the last row: the safe choice first and outlined, the risky one filled.
    let row = Rect::new(inner.x, inner.bottom().saturating_sub(2), inner.width, 1);
    let cancel = " Esc  Cancel ";
    let buttons = Line::from(vec![
        Span::raw("  "),
        Span::styled(
            cancel,
            Style::default()
                .fg(theme().white)
                .bg(theme().raised)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw("   "),
        Span::styled(
            confirm,
            Style::default()
                .fg(theme().black)
                .bg(accent)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(Paragraph::new(buttons), row);
}

fn close_dialog_area(area: Rect) -> Rect {
    centered_fixed(76, 10, area)
}

fn close_dialog_buttons(area: Rect) -> (Rect, Rect) {
    let y = area.bottom().saturating_sub(3);
    (
        Rect::new(area.x.saturating_add(2), y, 12, 1),
        Rect::new(area.right().saturating_sub(17), y, 15, 1),
    )
}

fn contains(area: Rect, column: u16, row: u16) -> bool {
    column >= area.x && column < area.right() && row >= area.y && row < area.bottom()
}

/// One finder for every list: fuzzy input on top, ranked rows with highlighted matches and
/// right-aligned details, an SQL preview where it helps, and a single footer of hints.
fn draw_finder(frame: &mut Frame, app: &App) {
    let Some(finder) = &app.finder else {
        return;
    };
    let palette_keys = if app.keymap == crate::app::Keymap::Vim {
        "Ctrl-Shift-P · :"
    } else {
        "Ctrl-P"
    };
    let matches = app.finder_matches();
    let (title, shortcut, placeholder, width, height) = match finder.kind {
        FinderKind::SavedQueries => (
            "Saved queries",
            "Space f f",
            "search names and SQL…",
            86,
            80,
        ),
        FinderKind::History => ("Query history", "Space f h", "search past queries…", 86, 80),
        FinderKind::Tables => ("Tables", "Space f t", "search tables and schemas…", 70, 64),
        FinderKind::Commands => ("Commands", palette_keys, "search every action…", 72, 64),
        FinderKind::Connections => (
            "Connect to PostgreSQL",
            "Space C",
            "paste a connection URL or search saved…",
            80,
            60,
        ),
        FinderKind::EditingStyle => ("Welcome to Mantra", "", "", 70, 40),
        FinderKind::Theme => ("Theme", "Space t", "search themes…", 60, 50),
    };
    let area = centered_rect(width, height, frame.area());
    clear(frame, area);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(theme().rule))
        .title(Line::from(vec![
            Span::raw(" "),
            Span::styled(
                title,
                Style::default()
                    .fg(theme().cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw(" "),
        ]))
        .title(
            Line::styled(
                if shortcut.is_empty() {
                    String::new()
                } else {
                    format!(" {shortcut} ")
                },
                Style::default().fg(theme().dim),
            )
            .right_aligned(),
        )
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);

    let has_input = finder.kind != FinderKind::EditingStyle;
    let sections = Layout::vertical([
        Constraint::Length(if has_input { 1 } else { 2 }),
        Constraint::Length(1),
        Constraint::Min(3),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .split(inner);
    let rule = |area: Rect| {
        Paragraph::new("─".repeat(area.width as usize)).style(Style::default().fg(theme().rule))
    };

    // Input row: prompt, query (passwords masked), and a right-aligned match counter.
    if has_input {
        let shown = if finder.kind == FinderKind::Connections {
            crate::database::connection::without_password(&finder.input)
        } else {
            finder.input.clone()
        };
        let counter = if finder.items.is_empty() {
            String::new()
        } else {
            format!("{}/{}", matches.len(), finder.items.len())
        };
        let mut spans = vec![Span::styled(
            "› ",
            Style::default()
                .fg(theme().cyan)
                .add_modifier(Modifier::BOLD),
        )];
        if shown.is_empty() {
            spans.push(Span::styled(placeholder, Style::default().fg(theme().dim)));
        } else {
            spans.push(Span::raw(shown.clone()));
            if shown.len() < finder.input.trim().len() {
                spans.push(Span::styled(
                    "  (password hidden)",
                    Style::default().fg(theme().dim),
                ));
            }
        }
        frame.render_widget(Paragraph::new(Line::from(spans)), sections[0]);
        frame.render_widget(
            Paragraph::new(Line::styled(counter, Style::default().fg(theme().dim)).right_aligned()),
            sections[0],
        );
        frame.set_cursor_position((
            sections[0]
                .x
                .saturating_add(2 + shown.chars().count() as u16),
            sections[0].y,
        ));
    } else {
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(
                    "How should the SQL editor work?",
                    Style::default().add_modifier(Modifier::BOLD),
                ),
                Line::styled(
                    "Switch any time: Ctrl-P, then search \"editing style\".",
                    Style::default().fg(theme().dim),
                ),
            ]),
            sections[0],
        );
    }
    frame.render_widget(rule(sections[1]), sections[1]);

    // Body: the list, plus an SQL preview beside it (wide) or below it (narrow).
    let previews = matches!(finder.kind, FinderKind::SavedQueries | FinderKind::History);
    let body = sections[2];
    let (list_area, preview_area) = if previews && body.width >= 100 {
        let columns = Layout::horizontal([
            Constraint::Percentage(52),
            Constraint::Length(3),
            Constraint::Min(20),
        ])
        .split(body);
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(" │ ", Style::default().fg(theme().rule));
                body.height as usize
            ]),
            columns[1],
        );
        (columns[0], Some(columns[2]))
    } else if previews {
        let rows = Layout::vertical([
            Constraint::Percentage(55),
            Constraint::Length(1),
            Constraint::Min(3),
        ])
        .split(body);
        frame.render_widget(rule(rows[1]), rows[1]);
        (rows[0], Some(rows[2]))
    } else {
        (body, None)
    };

    if let Some(message) = finder_empty_state(finder, &matches) {
        let top = list_area.height.saturating_sub(message.len() as u16) / 2;
        let mut lines = vec![Line::from(""); top as usize];
        lines.extend(message);
        frame.render_widget(Paragraph::new(lines).centered(), list_area);
    } else {
        let visible_rows = list_area.height.max(1) as usize;
        let start = finder
            .selected
            .saturating_sub(visible_rows.saturating_sub(1));
        let lines = matches
            .iter()
            .enumerate()
            .skip(start)
            .take(visible_rows)
            .map(|(position, index)| {
                finder_row(
                    app,
                    &finder.items[*index],
                    position == finder.selected,
                    list_area.width as usize,
                )
            })
            .collect::<Vec<_>>();
        frame.render_widget(Paragraph::new(lines), list_area);
    }

    if let Some(preview_area) = preview_area {
        let selected = matches
            .get(finder.selected)
            .and_then(|index| finder.items.get(*index));
        let mut lines = Vec::new();
        if let Some(item) = selected {
            let heading = match item {
                FinderItem::Saved(saved) => std::path::Path::new(&saved.file_path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("query.sql")
                    .to_owned(),
                FinderItem::History(entry) => format!(
                    "{} · {}",
                    if entry.success { "succeeded" } else { "failed" },
                    entry.executed_at
                ),
                _ => String::new(),
            };
            lines.push(Line::styled(heading, Style::default().fg(theme().dim)));
            lines.push(Line::from(""));
            lines.extend(crate::sql::highlight::lines(item.sql()));
            if let FinderItem::History(entry) = item
                && let Some(error) = &entry.error
            {
                lines.push(Line::from(""));
                lines.push(Line::styled(
                    format!("PostgreSQL: {error}"),
                    Style::default().fg(theme().red),
                ));
            }
        }
        frame.render_widget(
            Paragraph::new(lines).wrap(Wrap { trim: false }),
            preview_area,
        );
    }

    // Footer: keys in the accent color, labels dimmed.
    frame.render_widget(rule(sections[3]), sections[3]);
    let hints: &[(&str, &str)] = match finder.kind {
        FinderKind::EditingStyle => &[("↑↓", "choose"), ("⏎", "confirm")],
        FinderKind::Connections => &[
            ("↑↓", "move"),
            ("⏎", "connect"),
            ("^D", "forget"),
            ("^U", "clear"),
            ("esc", "close"),
        ],
        FinderKind::Commands => &[
            ("↑↓", "move"),
            ("⏎", "run"),
            ("^U", "clear"),
            ("esc", "close"),
        ],
        FinderKind::Theme => &[("↑↓", "preview"), ("⏎", "keep"), ("esc", "revert")],
        _ => &[
            ("↑↓", "move"),
            ("⏎", "open"),
            ("^U", "clear"),
            ("esc", "close"),
        ],
    };
    let mut footer = Vec::new();
    for (key, label) in hints {
        footer.push(Span::styled(*key, Style::default().fg(theme().cyan)));
        footer.push(Span::styled(
            format!(" {label}   "),
            Style::default().fg(theme().dim),
        ));
    }
    frame.render_widget(Paragraph::new(Line::from(footer)), sections[4]);
}

/// The centered message shown instead of rows, or None when there are rows to show.
fn finder_empty_state(
    finder: &crate::app::FinderState,
    matches: &[usize],
) -> Option<Vec<Line<'static>>> {
    let bold = Style::default().add_modifier(Modifier::BOLD);
    let dim = Style::default().fg(theme().dim);
    if finder.kind == FinderKind::Connections
        && crate::app::looks_like_connection_string(&finder.input)
    {
        return Some(vec![
            Line::styled("Press Enter to connect", bold.fg(theme().green)),
            Line::styled("the password, if any, is never saved", dim),
        ]);
    }
    if finder.items.is_empty() && finder.input.is_empty() {
        return Some(match finder.kind {
            FinderKind::Connections => vec![
                Line::styled("No saved connections yet", bold),
                Line::from(""),
                Line::styled("Paste one, for example:", dim),
                Line::styled("postgres://user@localhost:5432/app", dim),
                Line::styled("postgres://user@db.example.com/app?sslmode=require", dim),
                Line::styled("host=db.internal dbname=app user=me", dim),
                Line::from(""),
                Line::styled("Passwords are asked for, or read from ~/.pgpass", dim),
            ],
            FinderKind::SavedQueries => vec![
                Line::styled("No saved queries yet", bold),
                Line::styled("Ctrl-S in the editor saves the current query", dim),
            ],
            FinderKind::History => vec![
                Line::styled("No history yet", bold),
                Line::styled("every query you run is recorded here", dim),
            ],
            FinderKind::Tables => vec![
                Line::styled("No tables in this database", bold),
                Line::styled("connect to another one with Space C", dim),
            ],
            FinderKind::Commands | FinderKind::EditingStyle | FinderKind::Theme => {
                vec![Line::styled("Nothing here", bold)]
            }
        });
    }
    matches.is_empty().then(|| {
        vec![
            Line::styled("No matches", bold),
            Line::styled(format!("for “{}”", finder.input.trim()), dim),
            Line::styled("Ctrl-U clears the search", dim),
        ]
    })
}

/// `▌ title  detail ……… meta`, with fuzzy-matched characters highlighted.
fn finder_row(app: &App, item: &FinderItem, selected: bool, width: usize) -> Line<'static> {
    let background = if selected {
        Style::default().bg(theme().selected_bg)
    } else {
        Style::default()
    };
    let title = item.title();
    let detail = item.detail();
    let meta = item.meta();
    let hits = app.finder_highlights(&item.search_text());
    let meta_width = meta.chars().count();
    // Keep at least 16 columns for the title; drop the meta when it would crowd it.
    let show_meta = meta_width > 0 && width >= meta_width + 2 + 16 + 2;
    let mut room = width.saturating_sub(2 + if show_meta { meta_width + 2 } else { 0 });

    let mut spans = vec![if selected {
        Span::styled("▌ ", background.fg(theme().cyan))
    } else {
        Span::raw("  ")
    }];
    let title_style = if selected {
        background.add_modifier(Modifier::BOLD)
    } else {
        background
    };
    let title_chars = title.chars().count();
    spans.extend(highlighted(&title, 0, &hits, title_style, &mut room));
    if !detail.is_empty() && room > 4 {
        spans.push(Span::styled("  ", background));
        room -= 2;
        spans.extend(highlighted(
            &detail,
            title_chars + 2,
            &hits,
            background.fg(theme().dim),
            &mut room,
        ));
    }
    if show_meta {
        spans.push(Span::styled(" ".repeat(room + 2), background));
        spans.push(Span::styled(
            meta,
            background.fg(if selected { theme().gray } else { theme().dim }),
        ));
    } else {
        spans.push(Span::styled(" ".repeat(room), background));
    }
    Line::from(spans)
}

/// Splits `text` into runs of matched and unmatched characters, consuming `room` columns.
/// `offset` is where `text` starts within the searched string the hit positions refer to.
fn highlighted(
    text: &str,
    offset: usize,
    hits: &[usize],
    base: Style,
    room: &mut usize,
) -> Vec<Span<'static>> {
    let total = text.chars().count();
    let fits = total <= *room;
    let keep = if fits { total } else { room.saturating_sub(1) };
    let mut spans: Vec<Span<'static>> = Vec::new();
    let mut run = String::new();
    let mut run_hit = false;
    for (index, character) in text.chars().take(keep).enumerate() {
        let hit = hits.binary_search(&(offset + index)).is_ok();
        if hit != run_hit && !run.is_empty() {
            spans.push(Span::styled(
                std::mem::take(&mut run),
                match_style(base, run_hit),
            ));
        }
        run_hit = hit;
        run.push(character);
    }
    if !fits && *room > 0 {
        if !run.is_empty() {
            spans.push(Span::styled(
                std::mem::take(&mut run),
                match_style(base, run_hit),
            ));
        }
        run_hit = false;
        run.push('…');
    }
    if !run.is_empty() {
        spans.push(Span::styled(run, match_style(base, run_hit)));
    }
    *room = room.saturating_sub(if fits { total } else { *room });
    spans
}

fn match_style(base: Style, hit: bool) -> Style {
    if hit {
        base.fg(theme().yellow)
            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
    } else {
        base
    }
}

fn draw_cell_viewer(frame: &mut Frame, app: &App) {
    let Some(viewer) = &app.cell_viewer else {
        return;
    };
    if let Some(plan) = &viewer.plan {
        draw_plan_report(frame, plan, viewer.scroll);
        return;
    }
    let area = centered_rect(76, 72, frame.area());
    clear(frame, area);
    let block = Block::default()
        .title(format!(" {} ", viewer.title))
        .title_style(
            Style::default()
                .fg(theme().yellow)
                .add_modifier(Modifier::BOLD),
        )
        .title_bottom(Line::styled(
            " j/k scroll  •  y copy  •  Esc close ",
            Style::default().fg(theme().light_blue),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme().cyan))
        .padding(Padding::horizontal(1));
    let style = if viewer.raw == crate::results::NULL {
        Style::default()
            .fg(theme().dark_gray)
            .add_modifier(Modifier::ITALIC)
    } else {
        Style::default()
    };
    frame.render_widget(
        Paragraph::new(viewer.value.as_str())
            .style(style)
            .wrap(Wrap { trim: false })
            .scroll((viewer.scroll, 0))
            .block(block),
        area,
    );
}

/// An explained query plan: metric cards on top, then the plan steps with cost bars, then
/// findings with their fix SQL.
fn draw_plan_report(frame: &mut Frame, plan: &crate::plan::PlanReport, scroll: u16) {
    use crate::plan::{ANALYZE_HINT, cost, meaning};
    let area = centered_rect(86, 84, frame.area());
    clear(frame, area);
    let dim = Style::default().fg(theme().dim);
    let key = Style::default()
        .fg(theme().cyan)
        .add_modifier(Modifier::BOLD);
    let block = Block::default()
        .borders(Borders::ALL)
        .border_type(ratatui::widgets::BorderType::Rounded)
        .border_style(Style::default().fg(theme().rule))
        .title(Line::from(vec![
            Span::raw(" "),
            Span::styled("Query plan", key),
            Span::raw(" "),
        ]))
        .title(
            Line::styled(
                if plan.analyzed() {
                    " EXPLAIN ANALYZE · measured "
                } else {
                    " EXPLAIN · estimates "
                },
                dim,
            )
            .right_aligned(),
        )
        .title_bottom(Line::from(vec![
            Span::raw(" "),
            Span::styled("j/k", key),
            Span::styled(" scroll   ", dim),
            Span::styled("y", key),
            Span::styled(" copy report   ", dim),
            Span::styled("f", key),
            Span::styled(" copy fixes   ", dim),
            Span::styled("a", key),
            Span::styled(" add fixes to query   ", dim),
            Span::styled("Esc", key),
            Span::styled(" close ", dim),
        ]))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let [cards, body] = Layout::vertical([Constraint::Length(4), Constraint::Min(1)]).areas(inner);

    // Metric cards.
    let root_actual = plan.steps.first().and_then(|step| step.actual);
    let (warnings, notes) = (plan.warnings(), plan.notes());
    let time_color = |ms: f64| {
        if ms < 100.0 {
            theme().green
        } else if ms < 1_000.0 {
            theme().yellow
        } else {
            theme().red
        }
    };
    let metrics: [(&str, String, Color); 5] = [
        ("COST", cost(plan.cost), theme().cyan),
        (
            "ROWS",
            match root_actual {
                Some((rows, _)) => format!("{rows} / ~{}", plan.rows),
                None => format!("~{}", plan.rows),
            },
            theme().white,
        ),
        (
            "TIME",
            plan.execution_ms
                .map_or_else(|| "not run".into(), |ms| format!("{ms:.2} ms")),
            plan.execution_ms.map_or(theme().dim, time_color),
        ),
        (
            "PLAN TIME",
            plan.planning_ms
                .map_or_else(|| "—".into(), |ms| format!("{ms:.2} ms")),
            plan.planning_ms.map_or(theme().dim, time_color),
        ),
        (
            "FINDINGS",
            match (warnings, notes) {
                (0, 0) => "✓ none".into(),
                (0, notes) => format!("{notes} note{}", plural(notes)),
                (warnings, 0) => format!("{warnings} warning{}", plural(warnings)),
                (warnings, notes) => format!("{warnings} ⚠ · {notes} ℹ"),
            },
            if warnings > 0 {
                theme().red
            } else if notes > 0 {
                theme().yellow
            } else {
                theme().green
            },
        ),
    ];
    let columns = Layout::horizontal([Constraint::Ratio(1, 5); 5]).split(cards);
    for ((label, value, color), column) in metrics.into_iter().zip(columns.iter()) {
        let card = Block::default()
            .borders(Borders::ALL)
            .border_type(ratatui::widgets::BorderType::Rounded)
            .border_style(Style::default().fg(theme().rule))
            .padding(Padding::horizontal(1));
        frame.render_widget(
            Paragraph::new(vec![
                Line::styled(label, dim.add_modifier(Modifier::BOLD)),
                Line::styled(
                    value,
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
            ])
            .block(card),
            *column,
        );
    }

    // Plan steps, then findings.
    let heading = |title: &str| {
        Line::from(vec![
            Span::styled(format!("{title} "), dim.add_modifier(Modifier::BOLD)),
            Span::styled(
                "─".repeat(usize::from(body.width).saturating_sub(title.len() + 1)),
                Style::default().fg(theme().rule),
            ),
        ])
    };
    const BAR: usize = 10;
    let width = usize::from(body.width);
    // Continuation lines line up under the step name: bar, space, "100%", two spaces.
    let gutter = " ".repeat(BAR + 7);
    // Findings first: they are what to act on; the plan tree below explains them.
    let mut lines = vec![Line::default(), heading("FINDINGS")];
    if plan.findings.is_empty() {
        lines.push(Line::styled(
            "✓ No problems found in this plan.",
            Style::default()
                .fg(theme().green)
                .add_modifier(Modifier::BOLD),
        ));
    }
    for finding in &plan.findings {
        if let Some(sql) = finding.strip_prefix("   fix: ") {
            let code = Style::default().bg(theme().selected_bg);
            for (index, part) in wrap_words(sql, width.saturating_sub(7).max(20))
                .into_iter()
                .enumerate()
            {
                lines.push(Line::from(vec![
                    Span::raw("  "),
                    Span::styled(
                        if index == 0 { " ❯ " } else { "   " },
                        code.fg(theme().green).add_modifier(Modifier::BOLD),
                    ),
                    Span::styled(format!("{part} "), code.fg(theme().green)),
                ]));
            }
            lines.push(Line::default());
            continue;
        }
        let (icon, color, text) = match finding.split_once(' ') {
            Some(("⚠", text)) => ("⚠", theme().red, text),
            Some(("ℹ", text)) => ("ℹ", theme().blue, text),
            _ => (" ", theme().white, finding.as_str()),
        };
        for (index, part) in wrap_words(text, width.saturating_sub(2).max(20))
            .into_iter()
            .enumerate()
        {
            lines.push(Line::from(vec![
                Span::styled(
                    if index == 0 {
                        format!("{icon} ")
                    } else {
                        "  ".into()
                    },
                    Style::default().fg(color).add_modifier(Modifier::BOLD),
                ),
                Span::raw(part),
            ]));
        }
    }
    lines.push(Line::default());
    lines.push(heading("PLAN"));
    for step in &plan.steps {
        let filled = ((step.share / 100.0 * BAR as f64).round() as usize).min(BAR);
        let heat = if step.share >= 50.0 {
            theme().red
        } else if step.share >= 20.0 {
            theme().yellow
        } else {
            theme().green
        };
        let kind_color = match step.kind.as_str() {
            "Seq Scan" => theme().yellow,
            kind if kind.contains("Index") || kind.starts_with("Bitmap") => theme().green,
            kind if kind.contains("Join") || kind == "Nested Loop" || kind == "Hash" => {
                theme().blue
            }
            "Sort" | "Incremental Sort" | "Aggregate" | "HashAggregate" | "GroupAggregate"
            | "Group" | "Unique" | "WindowAgg" => theme().magenta,
            _ => theme().cyan,
        };
        let indent = "   ".repeat(step.depth);
        lines.push(Line::from(vec![
            Span::styled("█".repeat(filled), Style::default().fg(heat)),
            Span::styled("░".repeat(BAR - filled), Style::default().fg(theme().rule)),
            Span::styled(
                format!(" {:>3.0}%  ", step.share),
                Style::default().fg(heat),
            ),
            Span::styled(
                format!("{indent}{}", if step.depth == 0 { "● " } else { "└─ " }),
                Style::default().fg(theme().rule),
            ),
            Span::styled(
                step.kind.clone(),
                Style::default().fg(kind_color).add_modifier(Modifier::BOLD),
            ),
            Span::raw(step.target.clone()),
        ]));
        // Everything under the step name wraps under its own indent, keeping the bars clear.
        let under = format!(
            "{gutter}{indent}{}",
            if step.depth == 0 { "  " } else { "   " }
        );
        let room = width.saturating_sub(under.chars().count()).max(20);
        let mut summary = format!(
            "{} · ~{} rows · cost {}",
            meaning(&step.kind),
            step.rows,
            cost(step.cost)
        );
        if let Some((rows, ms)) = step.actual {
            summary.push_str(&format!(" · actual {rows} rows in {ms:.2} ms"));
        }
        for part in wrap_words(&summary, room) {
            lines.push(Line::from(vec![
                Span::raw(under.clone()),
                Span::styled(part, dim.add_modifier(Modifier::ITALIC)),
            ]));
        }
        for detail in &step.details {
            for (index, part) in wrap_words(detail, room.saturating_sub(2).max(18))
                .into_iter()
                .enumerate()
            {
                let mut spans = vec![
                    Span::raw(under.clone()),
                    Span::styled("│ ", Style::default().fg(theme().rule)),
                ];
                match part.split_once(": ").filter(|_| index == 0) {
                    Some((label, rest)) => {
                        spans.push(Span::styled(
                            format!("{label}: "),
                            Style::default().fg(theme().magenta),
                        ));
                        spans.push(Span::raw(rest.to_owned()));
                    }
                    None => spans.push(Span::raw(part)),
                }
                lines.push(Line::from(spans));
            }
        }
    }

    if !plan.analyzed() {
        lines.push(Line::default());
        lines.extend(
            wrap_words(ANALYZE_HINT, width.max(20))
                .into_iter()
                .map(|part| Line::styled(part, dim.add_modifier(Modifier::ITALIC))),
        );
    }
    frame.render_widget(Paragraph::new(lines).scroll((scroll, 0)), body);
}

/// Greedy word wrap to `width` characters; words longer than a line are split.
fn wrap_words(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line = String::new();
    for word in text.split(' ') {
        let mut word = word.to_owned();
        while word.chars().count() > width {
            if !line.is_empty() {
                lines.push(std::mem::take(&mut line));
            }
            let head = word.chars().take(width).collect::<String>();
            word = word.chars().skip(width).collect();
            lines.push(head);
        }
        let needed = line.chars().count() + usize::from(!line.is_empty()) + word.chars().count();
        if needed > width && !line.is_empty() {
            lines.push(std::mem::take(&mut line));
        }
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(&word);
    }
    if !line.is_empty() || lines.is_empty() {
        lines.push(line);
    }
    lines
}

fn plural(count: usize) -> &'static str {
    if count == 1 { "" } else { "s" }
}

/// Shortens text to `width` characters, ending with an ellipsis when cut.
fn draw_password_prompt(frame: &mut Frame, app: &App) {
    let Some(prompt) = &app.password_prompt else {
        return;
    };
    let screen = frame.area();
    let width = (screen.width * 7 / 10).clamp(40.min(screen.width), screen.width);
    let height = 13.min(screen.height);
    let area = Rect::new(
        screen.x + (screen.width - width) / 2,
        screen.y + (screen.height - height) / 2,
        width,
        height,
    );
    clear(frame, area);
    let block = Block::default()
        .title(" Password required ")
        .title_style(
            Style::default()
                .fg(theme().yellow)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(theme().cyan))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let target = crate::database::connection::without_password(&prompt.connection);
    let mut lines = vec![
        Line::styled(target, Style::default().fg(theme().dark_gray)),
        Line::from(""),
        Line::from(vec![
            Span::styled("Password  ", Style::default().fg(theme().cyan)),
            Span::raw("•".repeat(prompt.input.chars().count())),
        ]),
        Line::from(""),
    ];
    if !prompt.message.is_empty() {
        lines.push(Line::styled(
            prompt.message.clone(),
            Style::default().fg(theme().red),
        ));
        lines.push(Line::from(""));
    }
    lines.push(Line::styled(
        "Enter connect  •  Esc cancel  •  never saved to disk",
        Style::default().fg(theme().light_blue),
    ));
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
    frame.set_cursor_position((
        inner
            .x
            .saturating_add(10 + prompt.input.chars().count() as u16),
        inner.y + 2,
    ));
}

fn draw_help(frame: &mut Frame, app: &App) {
    let area = centered_rect(76, 86, frame.area());
    clear(frame, area);
    let heading = |text: &'static str| {
        Line::styled(
            text,
            Style::default()
                .fg(theme().cyan)
                .add_modifier(Modifier::BOLD),
        )
    };
    let standard = app.keymap == crate::app::Keymap::Standard;
    let mut help = vec![heading("ESSENTIALS")];
    help.extend(if standard {
        vec![
            Line::from("Standard editing: the SQL editor is always ready for typing."),
            Line::from(""),
            key_line(
                "Ctrl-P · Ctrl-Shift-P",
                "Command palette: every action, searchable",
            ),
            key_line("F5 · Ctrl-Enter", "Run the statement under the cursor"),
            key_line(
                "F6 · Ctrl-Shift-Enter",
                "Run the whole buffer in one transaction",
            ),
            key_line("F7", "Explain the plan in plain language, with fixes"),
            key_line("\\health", "Database health check"),
            Line::from(
                "Prefer vim? Ctrl-P, type \"vim\", Enter (then Ctrl-Shift-P opens commands).",
            ),
            key_line("Ctrl-C", "Cancel the running query · twice to quit"),
            key_line("Ctrl-S", "Save the query"),
            key_line("Ctrl-Z / Ctrl-Y", "Undo / redo (a word at a time)"),
            key_line("Ctrl-/", "Comment or uncomment the line"),
            key_line("Alt-Backspace", "Delete the word before the cursor"),
            key_line("Ctrl-N / Ctrl-W", "New / close query tab"),
            key_line(
                "Ctrl-O / Ctrl-R / Ctrl-T",
                "Saved queries / history / find table",
            ),
            key_line("Tab / Ctrl-Space", "Accept / show SQL completion"),
            key_line("Esc", "Hide completion"),
        ]
    } else {
        vec![
            Line::from("Vim editing: NORMAL and INSERT modes, like Neovim."),
            Line::from(""),
            key_line(
                ": · Space Space",
                "Command palette: every action, searchable",
            ),
            key_line("i / Esc", "INSERT mode / back to NORMAL"),
            key_line("Space r · F5", "Run the statement under the cursor"),
            key_line("Space R · F6", "Run the whole buffer in one transaction"),
            key_line(
                "Space x · F7",
                "Explain the plan in plain language, with fixes",
            ),
            key_line("Space X", "EXPLAIN ANALYZE a read-only statement"),
            key_line("Space d h · \\health", "Database health check"),
            key_line("Space t", "Theme (live preview, Enter keeps, Esc reverts)"),
            key_line(
                "Ctrl-Shift-P · Space f g · Space Space · :",
                "Command palette and settings",
            ),
            key_line("Ctrl-C", "Cancel the running query · twice to quit"),
            key_line("Ctrl-S · Space f s", "Save / save as"),
            key_line("u / Ctrl-R", "Undo / redo"),
            key_line(
                "gcc · Ctrl-/",
                "Comment or uncomment the line (or selection)",
            ),
            key_line("Ctrl-W (insert)", "Delete the word before the cursor"),
            key_line(
                "d c y + w e b iw aw $ 0 G gg",
                "Delete, change, or yank by motion",
            ),
            key_line("dd cc yy · D C Y", "Whole line · to the line end"),
            key_line("p / P", "Paste after / before (lines go below / above)"),
            key_line("Space F", "Format the statement under the cursor"),
            key_line("Space n / Ctrl-W · Space b d", "New / close query tab"),
            key_line("gt / gT", "Next / previous query tab"),
            key_line(
                "Space f f / f h / f t",
                "Saved queries / history / find table",
            ),
            key_line("v then y / d", "Select, then copy / delete"),
            key_line("Tab / Ctrl-Space", "Accept / show SQL completion"),
        ]
    });
    help.extend([
        Line::from(""),
        heading("CONNECTIONS"),
        key_line("Space C", "Connect to a database (saved or pasted URL)"),
        key_line("Space c", "Reconnect after a dropped connection"),
        Line::from(""),
        heading("PANELS"),
        key_line(
            "Tab / Shift-Tab · 1 2 3",
            "Cycle panels / jump to Explorer, SQL, Results",
        ),
        key_line("Ctrl-h j k l", "Move focus left, down, up, right"),
        key_line("Space e", "Show or hide the Explorer"),
        key_line(
            "Enter (Explorer)",
            "Expand a node, or preview a table's rows",
        ),
        key_line("s (Explorer)", "Table structure: columns, keys, indexes"),
        key_line("h j k l (Results)", "Move the selected cell"),
        key_line(
            "y / yy / yc / ya (Results)",
            "Copy cell / row / column / all rows",
        ),
        key_line(
            "Enter / r (Results)",
            "View full cell / whole row as a record",
        ),
        key_line("e / dd (Results)", "Generate UPDATE / DELETE for the row"),
        key_line("Space d v", "Interactive schema diagram in your browser"),
        key_line("? · F1", "Open or close this help"),
        Line::from(""),
        Line::styled(
            "Press ? or Esc to close",
            Style::default().fg(theme().yellow),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(help).wrap(Wrap { trim: false }).block(
            Block::default()
                .title(" MANTRA HELP ")
                .title_style(
                    Style::default()
                        .fg(theme().yellow)
                        .add_modifier(Modifier::BOLD),
                )
                .borders(Borders::ALL)
                .border_style(Style::default().fg(theme().cyan))
                .padding(Padding::uniform(1)),
        ),
        area,
    );
}

fn panel_block(title: &str, active: bool) -> Block<'static> {
    let label = if active {
        format!(" {title} [ACTIVE] ")
    } else {
        format!(" {title} ")
    };
    Block::default()
        .title(label)
        .borders(Borders::ALL)
        .border_style(if active {
            Style::default()
                .fg(theme().yellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(theme().dark_gray)
        })
}

fn key_line<'a>(key: &'a str, description: &'a str) -> Line<'a> {
    Line::from(vec![
        Span::styled(
            format!("{key:<12}"),
            Style::default()
                .fg(theme().yellow)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(description),
    ])
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::vertical([
        Constraint::Percentage((100 - percent_y) / 2),
        Constraint::Percentage(percent_y),
        Constraint::Percentage((100 - percent_y) / 2),
    ])
    .split(area);
    Layout::horizontal([
        Constraint::Percentage((100 - percent_x) / 2),
        Constraint::Percentage(percent_x),
        Constraint::Percentage((100 - percent_x) / 2),
    ])
    .split(vertical[1])[1]
}

fn centered_fixed(width: u16, height: u16, area: Rect) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + area.width.saturating_sub(width) / 2,
        area.y + area.height.saturating_sub(height) / 2,
        width,
        height,
    )
}

#[cfg(test)]
mod wrap_tests {
    use super::{matching_bracket, wrap_words};

    #[test]
    fn brackets_match_forwards_and_backwards() {
        let sql = "count(f(x), (y))";
        assert_eq!(matching_bracket(sql, 5), Some((5, 15)));
        assert_eq!(
            matching_bracket(sql, 16),
            Some((5, 15)),
            "just after a closer"
        );
        assert_eq!(matching_bracket(sql, 8), Some((7, 9)));
        assert_eq!(matching_bracket("abc", 1), None);
        assert_eq!(matching_bracket("(open", 0), None);
    }

    #[test]
    fn words_wrap_within_width_and_long_words_split() {
        assert_eq!(
            wrap_words("reads every row of the table", 10),
            ["reads", "every row", "of the", "table"]
        );
        assert_eq!(wrap_words("abcdefghijkl x", 5), ["abcde", "fghij", "kl x"]);
        assert_eq!(wrap_words("", 5), [""]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(super::thousands(7), "7");
        assert_eq!(super::thousands(16693), "16,693");
        assert_eq!(super::thousands(1234567), "1,234,567");
    }

    #[test]
    fn editor_content_has_one_blank_row_below_tabs() {
        let (tabs, sql) = editor_areas(Rect::new(0, 0, 80, 20));

        assert_eq!(tabs.y, 1);
        assert_eq!(sql.y, tabs.bottom() + 1);
    }

    #[tokio::test]
    async fn results_show_command_counts_and_keep_returning_rows() {
        use crate::database::{DatabaseService, QueryResult};
        use ratatui::{Terminal, backend::TestBackend};

        let (database, _events) = DatabaseService::spawn();
        let mut app = App::new(database);
        app.focus = Focus::Results;
        app.result = Some(QueryResult {
            columns: Vec::new(),
            rows: Vec::new(),
            sources: Vec::new(),
            elapsed: std::time::Duration::from_millis(12),
            command_status: Some("1 row updated".into()),
        });
        let mut terminal = Terminal::new(TestBackend::new(120, 12)).unwrap();
        terminal
            .draw(|frame| draw_results(frame, frame.area(), &app))
            .unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(rendered.contains("1 row updated"));
        assert!(rendered.contains("Completed in 12ms"));

        let result = app.result.as_mut().unwrap();
        result.columns = vec!["name".into()];
        result.rows = vec![vec!["Alice updated".into()]];
        result.sources = vec![None];
        terminal
            .draw(|frame| {
                draw_results(frame, Rect::new(0, 0, 120, 10), &app);
                draw_status(frame, Rect::new(0, 11, 120, 1), &app);
            })
            .unwrap();
        let rendered: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(rendered.contains("Alice updated"));
        assert!(rendered.contains("1 row updated"));
    }

    #[tokio::test]
    async fn typing_and_backspace_after_comments_keep_text_and_cursor_aligned() {
        use crate::{action::Action, database::DatabaseService};
        use ratatui::{Terminal, backend::TestBackend};

        let (database, _events) = DatabaseService::spawn();
        let mut app = App::new(database);
        app.query =
            "UPDATE users\nSET name = 'Alice'\nWHERE id = 1;\n\n\n-- update users\n\n\n".into();
        app.cursor = app.query.len();
        app.mode = Mode::Insert;
        app.focus = Focus::Editor;
        let mut terminal = Terminal::new(TestBackend::new(100, 20)).unwrap();
        let mut expected = app.query.clone();

        let actions = "select λ"
            .chars()
            .map(Action::Insert)
            // Delete the typed text, the blank lines and the comment's newline.
            .chain(std::iter::repeat_n(Action::Backspace, 11))
            .chain([Action::Insert('\n'), Action::Insert('S')]);
        for action in actions {
            match action {
                Action::Insert(character) => expected.push(character),
                Action::Backspace => {
                    expected.pop();
                }
                _ => unreachable!(),
            }
            app.update(action).await;
            assert_eq!(app.query, expected);
            assert_eq!(app.cursor, expected.len());
            terminal
                .draw(|frame| draw_editor(frame, frame.area(), &app))
                .unwrap();

            let (_, area) = editor_areas(Rect::new(0, 0, 100, 20));
            let source_lines: Vec<_> = expected.split('\n').collect();
            let gutter = source_lines.len().to_string().len().max(2) as u16 + 3;
            for (row, text) in source_lines.iter().enumerate() {
                let displayed: String = (0..text.chars().count())
                    .map(|column| {
                        terminal.backend().buffer()
                            [(area.x + gutter + column as u16, area.y + row as u16)]
                            .symbol()
                    })
                    .collect();
                assert_eq!(displayed, *text, "rendered row {}", row + 1);
            }
            terminal.backend_mut().assert_cursor_position((
                area.x + gutter + source_lines.last().unwrap().chars().count() as u16,
                area.y + source_lines.len() as u16 - 1,
            ));
        }
    }
}
