use ratatui::{
    Frame,
    layout::{Constraint, Direction, Layout, Margin, Rect},
    style::{Color, Modifier, Style},
    text::{Line, Span},
    widgets::{Block, Borders, Cell, Clear, Padding, Paragraph, Row, Table, Wrap},
};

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

pub fn draw(frame: &mut Frame, app: &App) {
    let outer = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Min(8),
            Constraint::Length(1),
        ])
        .split(frame.area());

    frame.render_widget(
        Paragraph::new(connection_header(app)).block(Block::default().borders(Borders::ALL)),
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

/// Header line: product, database, endpoint, server version, encryption, and locality.
fn connection_header(app: &App) -> Line<'static> {
    let mut spans = vec![Span::styled(
        " MANTRA ",
        Style::default().add_modifier(Modifier::BOLD),
    )];
    let dim = Style::default().fg(Color::DarkGray);
    match (app.connection, &app.server) {
        (ConnectionState::Connecting, _) => {
            spans.push(Span::styled(
                " ◌ connecting…",
                Style::default().fg(Color::Yellow),
            ));
        }
        (ConnectionState::Connected, Some(server)) => {
            spans.push(Span::styled(" ● ", Style::default().fg(Color::Green)));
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
                Span::styled("  TLS", Style::default().fg(Color::Green))
            } else if server.local {
                Span::styled("  no TLS", dim)
            } else {
                Span::styled("  UNENCRYPTED", Style::default().fg(Color::Yellow))
            });
            if app.read_only {
                spans.push(Span::styled(
                    "  READ-ONLY",
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                ));
            }
            if !server.local {
                spans.push(Span::styled(
                    "  REMOTE",
                    Style::default()
                        .fg(Color::Magenta)
                        .add_modifier(Modifier::BOLD),
                ));
            }
        }
        (ConnectionState::Connected, None) => {
            spans.push(Span::styled(" ● ", Style::default().fg(Color::Green)));
            spans.push(Span::raw(app.database_name.clone().unwrap_or_default()));
        }
        (ConnectionState::Disconnected, _) if app.server.is_some() || app.error.is_some() => {
            spans.push(Span::styled(
                " ● disconnected  ·  Space c reconnect",
                Style::default().fg(Color::Red),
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
            Line::styled(" Space C  connect", Style::default().fg(Color::DarkGray)),
            Line::styled(" ?        help", Style::default().fg(Color::DarkGray)),
        ],
        ConnectionState::Connecting => vec![Line::from(" Connecting…")],
        ConnectionState::Connected | ConnectionState::Disconnected => app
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
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else if entry.depth == 2 {
                    Style::default().fg(Color::Cyan)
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
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::LightBlue)
            };
            [Span::styled(label, style), Span::raw(" ")]
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(Line::from(tabs)), tabs_area);
    let mut highlighted = crate::sql::highlight::lines(&app.query);
    if app.mode == Mode::Visual
        && let Some(range) = app.visual_selection_range()
    {
        apply_visual_selection(&mut highlighted, range);
    }
    let line_count = highlighted.len().max(1);
    let gutter_width = line_count.to_string().len().max(2);
    let visible_height = sql_area.height.max(1) as usize;
    let scroll = cursor_line
        .saturating_sub(visible_height)
        .min(line_count.saturating_sub(visible_height));
    let visible = highlighted
        .into_iter()
        .enumerate()
        .skip(scroll)
        .take(visible_height)
        .map(|(index, line)| {
            let is_cursor_line = index + 1 == cursor_line;
            let number_style = if is_cursor_line {
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default().fg(Color::DarkGray)
            };
            let mut spans = vec![
                Span::styled(format!("{:>gutter_width$} ", index + 1), number_style),
                Span::styled("│ ", Style::default().fg(Color::DarkGray)),
            ];
            spans.extend(line.spans);
            Line::from(spans).style(if is_cursor_line {
                Style::default().bg(Color::Rgb(31, 34, 46))
            } else {
                Style::default()
            })
        })
        .collect::<Vec<_>>();
    frame.render_widget(Paragraph::new(visible), sql_area);
    if app.focus == Focus::Editor && !app.help_visible && !app.overlay_active() {
        let prefix = &app.query[..app.cursor];
        let row = prefix
            .chars()
            .filter(|character| *character == '\n')
            .count() as u16;
        let column = prefix
            .rsplit('\n')
            .next()
            .unwrap_or_default()
            .chars()
            .count() as u16;
        let x = sql_area
            .x
            .saturating_add(gutter_width as u16 + 3)
            .saturating_add(column)
            .min(sql_area.right().saturating_sub(1));
        let y = sql_area
            .y
            .saturating_add(row.saturating_sub(scroll as u16))
            .min(sql_area.bottom().saturating_sub(1));
        frame.set_cursor_position((x, y));
    }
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

fn apply_visual_selection(lines: &mut [Line<'static>], range: std::ops::Range<usize>) {
    let mut byte_index = 0;
    for line in lines {
        let mut rendered = Vec::new();
        for span in std::mem::take(&mut line.spans) {
            for character in span.content.chars() {
                let selected = range.contains(&byte_index);
                rendered.push(Span::styled(
                    character.to_string(),
                    if selected {
                        span.style.bg(Color::Blue).add_modifier(Modifier::BOLD)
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
        lines.push(Line::styled(
            message.to_owned(),
            Style::default().fg(Color::Red),
        ));
        if let Some(hint) = hint {
            lines.push(Line::from(""));
            lines.push(Line::from(vec![
                Span::styled(
                    "Hint ",
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(hint.to_owned(), Style::default().fg(Color::Yellow)),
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
                    Style::default().fg(Color::DarkGray),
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
                Span::styled(" / ", Style::default().fg(Color::Black).bg(Color::Yellow)),
                Span::raw(format!(" {}", app.result_filter)),
            ];
            spans.push(Span::styled(
                if app.result_filter_editing {
                    "   Enter keep  •  Esc clear"
                } else {
                    "   / edit  •  Esc clear"
                },
                Style::default().fg(Color::DarkGray),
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
                    .style(Style::default().fg(Color::DarkGray))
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
                .style(Style::default().fg(Color::Green))
                .block(block.padding(Padding::uniform(1))),
                area,
            );
            return;
        }
        let start_column = app.result_column.saturating_sub(1);
        let available = area.width.saturating_sub(7) as usize;
        let mut used = 0;
        let mut end_column = start_column;
        let mut widths = vec![Constraint::Length(5)];
        while end_column < result.columns.len() {
            let content_width = result
                .rows
                .iter()
                .filter_map(|row| row.get(end_column))
                .map(|value| value.chars().count())
                .max()
                .unwrap_or(0);
            let width = result.columns[end_column]
                .chars()
                .count()
                .max(content_width)
                .clamp(6, 24)
                + 2;
            if used + width > available && end_column > start_column {
                break;
            }
            used += width;
            widths.push(Constraint::Length(width as u16));
            end_column += 1;
        }
        let header = Row::new(
            std::iter::once(Cell::from("#")).chain(
                result.columns[start_column..end_column]
                    .iter()
                    .enumerate()
                    .map(|(offset, value)| {
                        let arrow = match app.result_sort {
                            Some((column, crate::results::SortDirection::Ascending))
                                if column == start_column + offset =>
                            {
                                " ▲"
                            }
                            Some((column, crate::results::SortDirection::Descending))
                                if column == start_column + offset =>
                            {
                                " ▼"
                            }
                            _ => "",
                        };
                        Cell::from(format!("{value}{arrow}"))
                    }),
            ),
        )
        .style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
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
                    .style(Style::default().fg(Color::DarkGray));
                let cells =
                    row[start_column..end_column]
                        .iter()
                        .enumerate()
                        .map(|(offset, value)| {
                            let column_index = start_column + offset;
                            let style = if row_index == app.result_row
                                && column_index == app.result_column
                            {
                                Style::default()
                                    .fg(Color::Black)
                                    .bg(Color::Yellow)
                                    .add_modifier(Modifier::BOLD)
                            } else if row_index == app.result_row {
                                Style::default().bg(Color::Rgb(45, 48, 60))
                            } else if value == "NULL" {
                                Style::default()
                                    .fg(Color::DarkGray)
                                    .add_modifier(Modifier::ITALIC)
                            } else {
                                Style::default()
                            };
                            Cell::from(value.as_str()).style(style)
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
                "No results yet  ·  Press Ctrl-Enter to run SQL"
            } else {
                "No results yet  ·  Press Space then r to run SQL"
            })
            .style(Style::default().fg(Color::DarkGray))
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
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default().fg(Color::Cyan)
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
                    Span::styled("Qualified name  ", Style::default().fg(Color::DarkGray)),
                    Span::styled(
                        format!("{}.{}", details.schema, details.name),
                        Style::default()
                            .fg(Color::Yellow)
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
                        .border_style(Style::default().fg(Color::DarkGray))
                        .padding(Padding::uniform(1)),
                ),
                sections[1],
            );
        }
        InspectorSection::Columns => {
            let header = Row::new(["#", "Column", "Type", "Null", "Key", "Default", "Comment"])
                .style(
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Cyan)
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
                    .fg(Color::Black)
                    .bg(Color::Cyan)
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
                    .fg(Color::Black)
                    .bg(Color::Cyan)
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
        Span::styled(format!("{label:<18}"), Style::default().fg(Color::DarkGray)),
        Span::styled(value, Style::default().fg(Color::LightBlue)),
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
    let before = &app.query[..app.cursor];
    let row = before.bytes().filter(|byte| *byte == b'\n').count() as u16;
    let column = before
        .rsplit('\n')
        .next()
        .unwrap_or_default()
        .chars()
        .count() as u16;
    let width = candidates
        .iter()
        .map(|item| item.len())
        .max()
        .unwrap_or(10)
        .max(18) as u16
        + 4;
    let width = width.max(50);
    let height = candidates.len() as u16 + 2;
    let x = editor_area
        .x
        .saturating_add(column + 1)
        .min(editor_area.right().saturating_sub(width));
    let y = editor_area
        .y
        .saturating_add(row + 2)
        .min(editor_area.bottom().saturating_sub(height));
    let popup = Rect::new(x, y, width.min(editor_area.width), height);
    frame.render_widget(Clear, popup);
    let lines = candidates
        .iter()
        .enumerate()
        .map(|(index, candidate)| {
            Line::styled(
                format!(" {candidate}"),
                if index == selected_completion {
                    Style::default().fg(Color::Black).bg(Color::Yellow)
                } else {
                    Style::default()
                },
            )
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .title(" Completion · C-Space open · C-n/p move · Enter ")
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan)),
        ),
        popup,
    );
}

fn draw_status(frame: &mut Frame, area: Rect, app: &App) {
    let connection = match app.connection {
        ConnectionState::Disconnected => "DISCONNECTED".to_owned(),
        ConnectionState::Connecting => "CONNECTING".to_owned(),
        ConnectionState::Connected => app
            .database_name
            .clone()
            .unwrap_or_else(|| "CONNECTED".into()),
    };
    let details = app
        .result
        .as_ref()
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
    } else if app.inspector.is_some() && app.focus == Focus::Results {
        "[/] Sections  •  p Preview  •  yy Schema  •  ya AI prompt"
    } else if app.focus == Focus::Results {
        "Enter View  •  s Sort  •  / Filter  •  x Export  •  y/yy Copy  •  e/dd Edit"
    } else if app.focus == Focus::Explorer {
        "Enter Open / preview rows  •  s Structure  •  : Commands  •  ? Help"
    } else if app.keymap == crate::app::Keymap::Standard {
        "Ctrl-Enter Run  •  Ctrl-P Commands  •  Ctrl-S Save  •  Ctrl-Z Undo  •  F1 Help"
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
    let mode = format!(" {} ", app.mode_label());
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
                    .fg(Color::Black)
                    .bg(match app.mode {
                        Mode::Normal => Color::LightBlue,
                        Mode::Insert => Color::Green,
                        Mode::Visual => Color::Magenta,
                    })
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(
                format!("{left}{}{hint} ", " ".repeat(gap)),
                Style::default().fg(Color::Gray).bg(Color::Rgb(35, 38, 52)),
            ),
        ])),
        area,
    );
}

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
        'D' => (" Leader › database ", &[("v", "visualize schema")]),
        'd' if app.focus == Focus::Results => (" Delete result ", &[("d", "delete row safely")]),
        'd' => (" Delete ", &[("d", "delete line")]),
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
    frame.render_widget(Clear, area);
    let lines = bindings
        .iter()
        .map(|(key, description)| {
            Line::from(vec![
                Span::styled(
                    format!(" {key:<4}"),
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                ),
                Span::styled(*description, Style::default().fg(Color::Gray)),
            ])
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::default()
                .title(title)
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::LightBlue)),
        ),
        area,
    );
}

fn draw_save_dialog(frame: &mut Frame, app: &App) {
    let Some(dialog) = &app.save_dialog else {
        return;
    };
    let area = centered_fixed(68, 8, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(if dialog.save_as {
            " Save query as "
        } else {
            " Save query "
        })
        .title_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Yellow))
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
            Span::styled("> ", Style::default().fg(Color::Cyan)),
            Span::raw(&dialog.input),
        ])),
        rows[0],
    );
    frame.render_widget(
        Paragraph::new("Stored for this database and mirrored to the project queries directory")
            .style(Style::default().fg(Color::DarkGray)),
        rows[1],
    );
    frame.render_widget(
        Paragraph::new("Enter save  •  Esc cancel").style(Style::default().fg(Color::LightBlue)),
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
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(" Close query tab? ")
        .title_style(Style::default().fg(Color::Red).add_modifier(Modifier::BOLD))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Red))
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
            Line::styled(warning, Style::default().fg(Color::Yellow)),
        ])
        .wrap(Wrap { trim: false }),
        inner,
    );
    let (cancel, confirm) = close_dialog_buttons(area);
    frame.render_widget(
        Paragraph::new(" [ Cancel ] ").style(
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        ),
        cancel,
    );
    frame.render_widget(
        Paragraph::new(" [ Close tab ] ").style(
            Style::default()
                .fg(Color::White)
                .bg(Color::Red)
                .add_modifier(Modifier::BOLD),
        ),
        confirm,
    );
}

fn draw_confirmation_dialog(frame: &mut Frame, app: &App) {
    let Some(dialog) = &app.confirmation_dialog else {
        return;
    };
    let area = centered_fixed(84, 15, frame.area());
    frame.render_widget(Clear, area);
    let sql = dialog
        .sql
        .lines()
        .take(6)
        .map(|line| Line::styled(line.to_owned(), Style::default().fg(Color::LightBlue)))
        .collect::<Vec<_>>();
    let mut lines = vec![Line::from(dialog.message.clone()), Line::from("")];
    lines.extend(sql);
    lines.extend([
        Line::from(""),
        Line::styled(
            "Enter confirm  •  Esc cancel",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }).block(
            Block::default()
                .title(format!(" {} ", dialog.title))
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Yellow)),
        ),
        area,
    );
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

fn draw_finder(frame: &mut Frame, app: &App) {
    let Some(finder) = &app.finder else {
        return;
    };
    let matches = app.finder_matches();
    let title = match finder.kind {
        FinderKind::SavedQueries => " Saved queries · <leader>ff ",
        FinderKind::History => " Query history · <leader>fh ",
        FinderKind::Tables => " Tables · <leader>ft ",
        FinderKind::Commands | FinderKind::Connections | FinderKind::EditingStyle => {
            draw_list_picker(frame, app, finder, &matches);
            return;
        }
    };
    let area = centered_rect(82, 76, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(title)
        .title_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .padding(Padding::uniform(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let sections = Layout::vertical([
        Constraint::Length(2),
        Constraint::Percentage(42),
        Constraint::Min(4),
        Constraint::Length(1),
    ])
    .split(inner);

    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("Find  ", Style::default().fg(Color::Cyan)),
            Span::raw(&finder.input),
        ]))
        .block(Block::default().borders(Borders::BOTTOM)),
        sections[0],
    );

    let visible_rows = sections[1].height.max(1) as usize;
    let start = finder
        .selected
        .saturating_sub(visible_rows.saturating_sub(1));
    let lines = matches
        .iter()
        .enumerate()
        .skip(start)
        .take(visible_rows)
        .map(|(match_index, item_index)| {
            let item = &finder.items[*item_index];
            Line::styled(
                format!(" {}", item.label()),
                if match_index == finder.selected {
                    Style::default()
                        .fg(Color::Black)
                        .bg(Color::Yellow)
                        .add_modifier(Modifier::BOLD)
                } else {
                    Style::default()
                },
            )
        })
        .collect::<Vec<_>>();
    frame.render_widget(
        Paragraph::new(if lines.is_empty() {
            vec![Line::styled(
                " No matching items",
                Style::default().fg(Color::DarkGray),
            )]
        } else {
            lines
        })
        .block(Block::default().title(format!(" {} matches ", matches.len()))),
        sections[1],
    );

    let selected_item = matches
        .get(finder.selected)
        .and_then(|index| finder.items.get(*index));
    let preview_title = selected_item.map_or_else(
        || " SQL preview ".into(),
        |item| match item {
            FinderItem::Saved(saved) => format!(
                " SQL preview · {} · {} ",
                saved.database_name,
                std::path::Path::new(&saved.file_path)
                    .file_name()
                    .and_then(|name| name.to_str())
                    .unwrap_or("query.sql")
            ),
            FinderItem::History(entry) => {
                let status = if entry.success { "success" } else { "failed" };
                format!(" SQL preview · {status} ")
            }
            FinderItem::Table { schema, table } => {
                format!(" Table inspector · {schema}.{table} ")
            }
            FinderItem::Command(_) | FinderItem::Connection(_) | FinderItem::EditingStyle(_) => {
                String::new()
            }
        },
    );
    let preview = selected_item.map_or_else(Vec::new, |item| {
        if let FinderItem::Table { schema, table } = item {
            return vec![
                Line::styled(
                    format!("Open {schema}.{table}"),
                    Style::default().fg(Color::Cyan),
                ),
                Line::from(""),
                Line::from("Press Enter to inspect columns, constraints, indexes, and storage."),
            ];
        }
        let mut lines = crate::sql::highlight::lines(item.sql());
        if let FinderItem::History(entry) = item
            && let Some(error) = &entry.error
        {
            lines.push(Line::from(""));
            lines.push(Line::styled(
                format!("PostgreSQL: {error}"),
                Style::default().fg(Color::Red),
            ));
        }
        lines
    });
    frame.render_widget(
        Paragraph::new(preview)
            .wrap(Wrap { trim: false })
            .block(Block::default().title(preview_title).borders(Borders::TOP)),
        sections[2],
    );
    frame.render_widget(
        Paragraph::new("Type to filter  •  Ctrl-n/p or ↑/↓ select  •  Enter open  •  Esc close")
            .style(Style::default().fg(Color::LightBlue)),
        sections[3],
    );
    frame.set_cursor_position((
        sections[0]
            .x
            .saturating_add(6 + finder.input.chars().count() as u16),
        sections[0].y,
    ));
}

/// Compact picker for commands, connections, and the first-run editing style choice.
fn draw_list_picker(
    frame: &mut Frame,
    app: &App,
    finder: &crate::app::FinderState,
    matches: &[usize],
) {
    let (title, prompt, footer, width, height) = match finder.kind {
        FinderKind::Commands => (
            " Commands ",
            "> ",
            "Type to filter  •  ↑/↓ select  •  Enter run  •  Esc close",
            70,
            60,
        ),
        FinderKind::Connections => (
            " Connect to PostgreSQL ",
            "URL ",
            "Enter connect  •  ↑/↓ saved  •  Ctrl-D forget  •  Esc close",
            80,
            60,
        ),
        _ => (
            " Welcome to Mantra — choose how the SQL editor works ",
            "",
            "↑/↓ select  •  Enter choose  •  change later from the command palette",
            74,
            36,
        ),
    };
    let area = centered_rect(width, height, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(title)
        .title_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let has_input = finder.kind != FinderKind::EditingStyle;
    let sections = Layout::vertical([
        Constraint::Length(if has_input { 2 } else { 1 }),
        Constraint::Min(3),
        Constraint::Length(1),
    ])
    .split(inner);
    if has_input {
        let shown = if finder.kind == FinderKind::Connections {
            crate::database::connection::without_password(&finder.input)
        } else {
            finder.input.clone()
        };
        let masked_suffix = if shown.len() < finder.input.trim().len() {
            " (password hidden)"
        } else {
            ""
        };
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(prompt, Style::default().fg(Color::Cyan)),
                Span::raw(shown.clone()),
                Span::styled(masked_suffix, Style::default().fg(Color::DarkGray)),
            ]))
            .block(Block::default().borders(Borders::BOTTOM)),
            sections[0],
        );
        frame.set_cursor_position((
            sections[0]
                .x
                .saturating_add((prompt.len() + shown.chars().count()) as u16),
            sections[0].y,
        ));
    }

    let mut lines = Vec::new();
    if finder.kind == FinderKind::Connections && finder.items.is_empty() && finder.input.is_empty()
    {
        let dim = Style::default().fg(Color::DarkGray);
        lines.extend([
            Line::from("No saved connections yet. Paste a connection string, for example:"),
            Line::from(""),
            Line::styled("  postgres://user@localhost:5432/app", dim),
            Line::styled("  postgres://user@db.example.com/app?sslmode=require", dim),
            Line::styled(
                "  host=db.tailnet.ts.net dbname=app user=me sslmode=require",
                dim,
            ),
            Line::from(""),
            Line::from("Passwords are never saved: Mantra asks for them, or reads ~/.pgpass."),
        ]);
    } else if finder.kind == FinderKind::Connections
        && crate::app::looks_like_connection_string(&finder.input)
    {
        lines.push(Line::styled(
            "Press Enter to connect to this connection string",
            Style::default().fg(Color::Green),
        ));
    } else {
        let visible_rows = sections[1].height.max(1) as usize;
        let start = finder
            .selected
            .saturating_sub(visible_rows.saturating_sub(1));
        for (match_index, item_index) in matches.iter().enumerate().skip(start).take(visible_rows) {
            let selected = match_index == finder.selected;
            let style = if selected {
                Style::default()
                    .fg(Color::Black)
                    .bg(Color::Yellow)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            let line = match &finder.items[*item_index] {
                FinderItem::Command(command) => {
                    let width = sections[1].width as usize;
                    let label_width = width.saturating_sub(command.keys.chars().count() + 3);
                    Line::from(vec![
                        Span::styled(
                            format!(" {:<label_width$} ", truncate(command.label, label_width)),
                            style,
                        ),
                        Span::styled(
                            format!("{} ", command.keys),
                            if selected {
                                style
                            } else {
                                Style::default().fg(Color::DarkGray)
                            },
                        ),
                    ])
                }
                FinderItem::Connection(connection) => Line::from(vec![
                    Span::styled(format!(" {:<34}", truncate(&connection.name, 34)), style),
                    Span::styled(
                        format!(
                            " {} ",
                            truncate(
                                &connection.connection,
                                (sections[1].width as usize).saturating_sub(38)
                            )
                        ),
                        if selected {
                            style
                        } else {
                            Style::default().fg(Color::DarkGray)
                        },
                    ),
                ]),
                item => Line::styled(format!(" {}", item.label()), style),
            };
            lines.push(line);
        }
        if lines.is_empty() {
            lines.push(Line::styled(
                " No matches",
                Style::default().fg(Color::DarkGray),
            ));
        }
    }
    frame.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: false }),
        sections[1],
    );
    frame.render_widget(
        Paragraph::new(footer).style(Style::default().fg(Color::LightBlue)),
        sections[2],
    );
    let _ = app;
}

fn draw_cell_viewer(frame: &mut Frame, app: &App) {
    let Some(viewer) = &app.cell_viewer else {
        return;
    };
    let area = centered_rect(76, 72, frame.area());
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(format!(" {} ", viewer.title))
        .title_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
        .title_bottom(Line::styled(
            " j/k scroll  •  y copy  •  Esc close ",
            Style::default().fg(Color::LightBlue),
        ))
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .padding(Padding::horizontal(1));
    let style = if viewer.raw == crate::results::NULL {
        Style::default()
            .fg(Color::DarkGray)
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

/// Shortens text to `width` characters, ending with an ellipsis when cut.
fn truncate(text: &str, width: usize) -> String {
    if text.chars().count() <= width {
        text.to_owned()
    } else if width == 0 {
        String::new()
    } else {
        let mut short = text.chars().take(width - 1).collect::<String>();
        short.push('…');
        short
    }
}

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
    frame.render_widget(Clear, area);
    let block = Block::default()
        .title(" Password required ")
        .title_style(
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        )
        .borders(Borders::ALL)
        .border_style(Style::default().fg(Color::Cyan))
        .padding(Padding::horizontal(1));
    let inner = block.inner(area);
    frame.render_widget(block, area);
    let target = crate::database::connection::without_password(&prompt.connection);
    let mut lines = vec![
        Line::styled(target, Style::default().fg(Color::DarkGray)),
        Line::from(""),
        Line::from(vec![
            Span::styled("Password  ", Style::default().fg(Color::Cyan)),
            Span::raw("•".repeat(prompt.input.chars().count())),
        ]),
        Line::from(""),
    ];
    if !prompt.message.is_empty() {
        lines.push(Line::styled(
            prompt.message.clone(),
            Style::default().fg(Color::Red),
        ));
        lines.push(Line::from(""));
    }
    lines.push(Line::styled(
        "Enter connect  •  Esc cancel  •  never saved to disk",
        Style::default().fg(Color::LightBlue),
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
    frame.render_widget(Clear, area);
    let heading = |text: &'static str| {
        Line::styled(
            text,
            Style::default()
                .fg(Color::Cyan)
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
                "Ctrl-P · Space Space",
                "Command palette: every action, searchable",
            ),
            key_line("Ctrl-Enter", "Run the statement under the cursor"),
            key_line(
                "Ctrl-Shift-Enter",
                "Run the whole buffer in one transaction",
            ),
            key_line("Ctrl-C", "Cancel the running query · twice to quit"),
            key_line("Ctrl-S", "Save the query"),
            key_line("Ctrl-Z / Ctrl-Y", "Undo / redo"),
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
            key_line("Ctrl-Enter · Space r", "Run the statement under the cursor"),
            key_line(
                "Ctrl-Shift-Enter · Space R",
                "Run the whole buffer in one transaction",
            ),
            key_line("Ctrl-C", "Cancel the running query · twice to quit"),
            key_line("Ctrl-S · Space f s", "Save / save as"),
            key_line("u / Ctrl-R", "Undo / redo"),
            key_line("Space n · Space b d", "New / close query tab"),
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
        key_line("y / yy (Results)", "Copy cell / row"),
        key_line("e / dd (Results)", "Generate UPDATE / DELETE for the row"),
        key_line("Space d v", "Interactive schema diagram in your browser"),
        key_line("? · F1", "Open or close this help"),
        Line::from(""),
        Line::styled(
            "Press ? or Esc to close",
            Style::default().fg(Color::Yellow),
        ),
    ]);
    frame.render_widget(
        Paragraph::new(help).wrap(Wrap { trim: false }).block(
            Block::default()
                .title(" MANTRA HELP ")
                .title_style(
                    Style::default()
                        .fg(Color::Yellow)
                        .add_modifier(Modifier::BOLD),
                )
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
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
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::DarkGray)
        })
}

fn key_line<'a>(key: &'a str, description: &'a str) -> Line<'a> {
    Line::from(vec![
        Span::styled(
            format!("{key:<12}"),
            Style::default()
                .fg(Color::Yellow)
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
mod tests {
    use super::*;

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
