//! Search overlay, prompt-style search/filter input box, and help modal.

use ratatui::Frame;
use ratatui::layout::{Position, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};
use rawr_core::catalog;

use super::format::truncate;
use super::sessions::{Row, session_rows};
use super::{HelpMode, Hits, below, centred, put, row_at};
use crate::state::{App, Focus, Target};
use crate::theme;

/// The search, over the columns: the results in session rows, each with
/// the line that matched.
pub(super) fn search_overlay(frame: &mut Frame<'_>, app: &App, area: Rect, hits: &mut Hits) {
    let rect = centred(
        area,
        area.width.saturating_sub(4).min(112),
        area.height.saturating_sub(1),
    );
    hits.cover(rect);
    frame.render_widget(Clear, rect);
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(Style::new().fg(theme::ACCENT))
        .title(" Search every session ")
        .title_bottom(Line::styled(" esc closes ", theme::dim()).right_aligned())
        .padding(Padding::horizontal(1));
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    results(frame, app, inner, hits);
}

fn results(frame: &mut Frame<'_>, app: &App, area: Rect, hits: &mut Hits) {
    let mut spans = if app.query.trim().is_empty() {
        vec![Span::styled(
            "Type to search prompts, titles, folders, and what Claude wrote",
            theme::dim(),
        )]
    } else {
        vec![
            Span::styled("Matches", theme::header()),
            Span::styled(format!("  {}", app.results.len()), theme::dim()),
        ]
    };
    if app.deep {
        let (read, total) = app.read;
        spans.push(Span::styled(
            format!("  · reading transcripts {read}/{total}…"),
            theme::dim(),
        ));
    }
    put(frame, row_at(area, area.y), Line::from(spans));
    let list = below(area, 2);
    let term = catalog::terms(&app.query).into_iter().next();
    let rows: Vec<Row<'_>> = app
        .results
        .iter()
        .enumerate()
        .map(|(index, hit)| Row {
            index,
            agent: &hit.agent,
            live: app.running(&hit.agent.session_id).is_some(),
            snippet: hit.snippet.as_deref(),
            prompts: Some(hit.prompts),
        })
        .collect();
    session_rows(
        frame,
        app,
        list,
        &rows,
        (Focus::Search, term.as_deref()),
        hits,
    );
}

/// The search box, drawn like Claude Code's prompt box: a rounded rule, a
/// `❯`, and the terminal's own cursor after the text. It holds the search,
/// or the focused column's filter.
pub(super) fn search_box(frame: &mut Frame<'_>, app: &App, area: Rect, hits: &mut Hits) {
    let column = app.at();
    let filter = app.filter(column);
    let searching = app.focus == Focus::Search;
    let typing = searching || app.filtering;
    let hovered = app.hover == Some(Target::Search);
    let border = if typing {
        Style::new().fg(theme::ACCENT)
    } else if hovered {
        Style::new().fg(Color::Indexed(244))
    } else {
        theme::line()
    };
    // What the filter narrows: the panes, the pane's sessions, or the
    // rows of the session's tab.
    let name = match column {
        Focus::Panes | Focus::Search => "panes",
        Focus::Sessions => "sessions",
        Focus::Session => "this tab",
    };
    let (mark, typed, title) = if searching {
        (
            "❯ ",
            app.query.as_str(),
            " search every session ".to_owned(),
        )
    } else if app.filtering || !filter.is_empty() {
        ("/ ", filter, format!(" filter {name} "))
    } else {
        ("", "", String::new())
    };
    let text = if typed.is_empty() && !typing {
        // A stand-in has no search to point to.
        let hint = if app.is_stand_in() {
            format!("filter {name}")
        } else {
            format!("filter {name}   ctrl+f search every session")
        };
        Line::from(vec![
            Span::styled("/ ", theme::dim()),
            Span::styled(hint, theme::dim()),
        ])
    } else {
        Line::from(vec![
            Span::styled(mark, Style::new().fg(theme::ACCENT)),
            Span::raw(typed.to_owned()),
        ])
    };
    let mut block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(border)
        // The bottom border carries what a footer would: a notice, else
        // where the keys are, so no row goes to either.
        .title_bottom(app.notice.as_ref().map_or_else(
            || Line::styled(" ? keys · ctrl+l layout ", theme::dim()).right_aligned(),
            |notice| {
                Line::styled(
                    format!(
                        " ▲ {} ",
                        truncate(notice, usize::from(area.width).saturating_sub(8))
                    ),
                    Style::new().fg(theme::WARNING),
                )
            },
        ));
    if !title.is_empty() {
        block = block.title(Line::styled(title, theme::dim()));
    }
    frame.render_widget(Paragraph::new(text).block(block), area);
    if typing {
        let typed = u16::try_from(typed.chars().count()).unwrap_or(u16::MAX);
        hits.cursor = Some(Position::new(
            (area.x + 3 + typed).min(area.right().saturating_sub(2)),
            area.y + 1,
        ));
    }
    hits.add(area, Target::Search);
}

pub(super) fn help(frame: &mut Frame<'_>, mode: HelpMode) {
    let keys: &[(&str, &str)] = match mode {
        HelpMode::StandIn => {
            // The keys of the panes column and the search do nothing here.
            &[
                ("tab", "the pane's sessions, the session"),
                ("← → h l", "the session's tabs"),
                ("↑ ↓ j k", "move the selection, or scroll the session"),
                ("enter", "open the session; resume it"),
                ("r", "resume the session here"),
                ("[  ]", "the session's tabs"),
                ("/", "filter what has focus; esc clears it"),
                ("ctrl+l", "rails or one view at a time"),
                ("click", "select or focus; click again to act"),
                ("wheel", "scroll the list under the pointer"),
                ("esc q", "quit"),
            ]
        }
        HelpMode::Full => &[
            ("1 2", "the panes, or the pane and its session"),
            ("tab", "panes, the pane's sessions, the session"),
            ("← → h l", "the session's tabs; past the first, the panes"),
            ("↑ ↓ j k", "move the selection, or scroll the session"),
            ("enter", "go to the pane; open the session; resume it"),
            ("g  r", "go to the pane; resume the session here"),
            ("s", "suspend an idle pane into a stand-in"),
            ("x", "close an opened pane"),
            ("[  ]", "the session's tabs"),
            ("/", "filter what has focus; esc clears it"),
            ("ctrl+f", "search every session; esc closes it"),
            ("ctrl+l", "rails or one view at a time"),
            ("click", "select or focus; click again to act"),
            ("wheel", "scroll the list under the pointer"),
            ("esc q", "back to the panes; quit from there"),
        ],
    };
    let lines: Vec<Line<'static>> = keys
        .iter()
        .map(|(key, what)| {
            Line::from(vec![
                Span::styled(format!("  {key:<10}"), Style::new().fg(theme::ACCENT)),
                Span::raw((*what).to_owned()),
            ])
        })
        .collect();
    let area = centred(
        frame.area(),
        70,
        u16::try_from(lines.len()).unwrap_or(0) + 4,
    );
    frame.render_widget(Clear, area);
    frame.render_widget(
        Paragraph::new(lines).block(
            Block::bordered()
                .border_type(BorderType::Rounded)
                .title(" Keys ")
                .title_bottom(Line::styled(" any key closes ", theme::dim()).centered())
                .border_style(Style::new().fg(theme::ACCENT))
                .padding(Padding::vertical(1)),
        ),
        area,
    );
}
