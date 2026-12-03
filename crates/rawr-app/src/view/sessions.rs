//! Pane session list and search-result session rows.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use rawr_core::protocol::Pane;
use rawr_core::session::Agent;
use rawr_core::status::Status;

use super::format::{centre_on, draw_bar, short_age, top_of, truncate, unique_name};
use super::panes::session_glyph;
use super::{Hits, SessionPresence, pad, put, row_at};
use crate::state::{self, App, Focus, Target};
use crate::theme::{self, RowTone};

/// One session in a list.
pub(super) struct Row<'a> {
    /// Its place in the list it comes from: the pane's sessions, or the
    /// results.
    pub(super) index: usize,
    pub(super) agent: &'a Agent,
    /// Whether a running Claude has it open.
    pub(super) live: bool,
    pub(super) snippet: Option<&'a str>,
    pub(super) prompts: Option<usize>,
}

/// What a session is doing, as its row says it.
enum Where {
    /// Its Claude runs in this pane, or in another pane of the sidebar.
    Pane(usize),
    /// A Claude has it open in a pane rawr has not recorded.
    Running,
    /// No Claude has it open; `r` resumes it.
    Resumable,
}

fn whereabouts(app: &App, row: &Row<'_>) -> Where {
    match app.running(&row.agent.session_id) {
        Some(index) => Where::Pane(index),
        None if row.live => Where::Running,
        None => Where::Resumable,
    }
}

/// The pane's sessions, one line each, under a header; at most a third of
/// `area`, scrolled to the selection. Returns the rows it took.
#[expect(
    clippy::too_many_lines,
    reason = "draws the sessions header and every row under it in one pass"
)]
pub(super) fn session_list(
    frame: &mut Frame<'_>,
    app: &App,
    area: Rect,
    pane: &Pane,
    hits: &mut Hits,
) -> u16 {
    let focused = app.focus == Focus::Sessions;
    let visible = app.visible_sessions();
    let filter = app.filter(Focus::Sessions);
    let scratch = pane
        .sessions
        .iter()
        .filter(|(agent, _)| {
            state::is_scratch(agent)
                && state::passes(filter, &format!("{} {}", agent.title, agent.cwd))
        })
        .count();
    let inner = pad(area, 1, 0);
    put(
        frame,
        row_at(inner, inner.y),
        Line::from(vec![
            Span::styled(
                "Sessions",
                if focused {
                    theme::header().fg(theme::ACCENT)
                } else {
                    theme::header()
                },
            ),
            Span::styled(format!("  {}", visible.len()), theme::dim()),
        ]),
    );
    let total = u16::try_from(visible.len()).unwrap_or(u16::MAX);
    let height = total
        .min((area.height / 3).max(3))
        .min(area.height.saturating_sub(2));
    let list = Rect {
        y: area.y + 1,
        height,
        ..area
    };
    hits.lists.push((list, Focus::Sessions));
    let selection = visible
        .iter()
        .position(|index| *index == app.session)
        .and_then(|at| u16::try_from(at).ok())
        .map(|at| (at, at + 1));
    let skip = top_of(
        app.scroll_of(Focus::Sessions),
        total,
        list.height,
        selection,
    );
    hits.tops.push((Focus::Sessions, skip));
    draw_bar(frame, app, hits, Focus::Sessions, list, skip, total);
    let rows = Rect {
        width: list.width.saturating_sub(u16::from(total > list.height)),
        ..list
    };
    if visible.is_empty() && !filter.is_empty() {
        put(
            frame,
            row_at(rows, rows.y),
            Line::styled(format!(" No session matches “{filter}”"), theme::dim()),
        );
    }
    for (offset, index) in visible
        .iter()
        .skip(usize::from(skip))
        .take(usize::from(rows.height))
        .enumerate()
    {
        let Some((agent, live)) = pane.sessions.get(*index) else {
            continue;
        };
        let cell = row_at(rows, rows.y + u16::try_from(offset).unwrap_or(0));
        let selected = *index == app.session;
        let hovered = app.hover == Some(Target::Session(*index));
        let presence = if *live {
            SessionPresence::Live
        } else {
            SessionPresence::Stopped
        };
        let (glyph, style) = session_glyph(app, agent, presence);
        let age = short_age(agent.idle);
        let room = usize::from(cell.width).saturating_sub(4 + age.chars().count() + 2);
        let title = truncate(&agent.title, room);
        let gap = room.saturating_sub(title.chars().count());
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(
                    if selected { "▌" } else { " " },
                    Style::new().fg(theme::ACCENT),
                ),
                Span::raw(" "),
                Span::styled(glyph, style),
                Span::raw(" "),
                Span::styled(
                    title,
                    if selected {
                        Style::new().add_modifier(Modifier::BOLD)
                    } else {
                        Style::new()
                    },
                ),
                Span::raw(" ".repeat(gap)),
                Span::styled(format!(" {age} "), theme::dim()),
            ]))
            .style(theme::row(if selected && focused {
                RowTone::Selected
            } else if hovered {
                RowTone::Hovered
            } else {
                RowTone::Plain
            })),
            cell,
        );
        hits.add(cell, Target::Session(*index));
    }
    let mut used = 1 + list.height;
    if scratch > 0 {
        let cell = row_at(area, list.bottom());
        let hovered = app.hover == Some(Target::Scratch);
        let text = if app.show_scratch {
            format!("  − hide {scratch} untitled sessions in temporary folders")
        } else {
            format!("  + {scratch} untitled sessions in temporary folders")
        };
        frame.render_widget(
            Paragraph::new(Line::styled(
                text,
                if hovered {
                    Style::new().fg(theme::ACCENT)
                } else {
                    theme::dim()
                },
            ))
            .style(theme::row(if hovered {
                RowTone::Hovered
            } else {
                RowTone::Plain
            })),
            cell,
        );
        hits.add(cell, Target::Scratch);
        used += 1;
    }
    used
}

/// Session rows: the status glyph, the title and its age; the line that
/// matched, with the search word lit; then the folder, where it runs, and
/// how many prompts it holds.
#[expect(
    clippy::too_many_lines,
    reason = "draws every line of a session row in one pass"
)]
pub(super) fn session_rows(
    frame: &mut Frame<'_>,
    app: &App,
    area: Rect,
    rows: &[Row<'_>],
    (list, term): (Focus, Option<&str>),
    hits: &mut Hits,
) {
    hits.lists.push((area, list));
    let (current, target): (usize, fn(usize) -> Target) = match list {
        Focus::Search => (app.result, Target::Result),
        Focus::Sessions | Focus::Panes | Focus::Session => (app.session, Target::Session),
    };
    let focused = app.focus == list;
    let height = row_height;
    let total: u16 = rows.iter().map(height).sum();
    let selection = rows.iter().position(|row| row.index == current).map(|at| {
        let start: u16 = rows.iter().take(at).map(height).sum();
        (start, start + rows.get(at).map_or(2, height))
    });
    let skip = top_of(app.scroll_of(list), total, area.height, selection);
    hits.tops.push((list, skip));
    draw_bar(frame, app, hits, list, area, skip, total);
    let area = Rect {
        width: area.width.saturating_sub(u16::from(total > area.height)),
        ..area
    };
    let mut y: u16 = 0;
    for row in rows {
        let tall = height(row);
        let top = y;
        y += tall;
        if top < skip {
            continue;
        }
        let at = area.y + (top - skip);
        if at + tall > area.bottom() {
            break;
        }
        let cell = Rect {
            y: at,
            height: tall,
            ..area
        };
        let selected = row.index == current;
        let hovered = app.hover == Some(target(row.index));
        let place = whereabouts(app, row);
        let (glyph, glyph_style, said) = match place {
            Where::Pane(pane) => {
                let status = app.panes.get(pane).map_or(Status::Idle, |pane| pane.status);
                let name = app.panes.get(pane).map_or_default(unique_name);
                let mine = list == Focus::Sessions && pane == app.pane;
                (
                    theme::glyph(status, app.frame),
                    theme::status(status),
                    if mine {
                        status.word().to_owned()
                    } else {
                        format!("{} in {name}", status.word())
                    },
                )
            }
            Where::Running => ("●", Style::new().fg(theme::WORKING), "running".to_owned()),
            Where::Resumable => ("○", theme::dim(), "resumable".to_owned()),
        };
        let age = short_age(row.agent.idle);
        let width = usize::from(cell.width);
        let room = width.saturating_sub(4 + age.chars().count() + 2);
        let title = truncate(&row.agent.title, room);
        let gap = room.saturating_sub(title.chars().count());
        let bar = Span::styled(
            if selected { "▌" } else { " " },
            Style::new().fg(theme::ACCENT),
        );
        let title_style = if selected {
            Style::new().add_modifier(Modifier::BOLD)
        } else {
            Style::new()
        };
        let mut lines = vec![Line::from(vec![
            bar.clone(),
            Span::raw(" "),
            Span::styled(glyph, glyph_style),
            Span::raw(" "),
            Span::styled(title, title_style),
            Span::raw(" ".repeat(gap)),
            Span::styled(format!(" {age} "), theme::dim()),
        ])];
        if let Some(snippet) = row.snippet {
            let mut spans = vec![bar.clone(), Span::raw("   ")];
            let room = width.saturating_sub(5);
            spans.extend(lit(&truncate(&centre_on(snippet, term, room), room), term));
            lines.push(Line::from(spans));
        }
        let mut facts = vec![row.agent.short_cwd(), said];
        if let Some(prompts) = row.prompts.filter(|count| *count > 0) {
            facts.push(format!("{prompts} prompts"));
        }
        lines.push(Line::from(vec![
            bar,
            Span::raw("   "),
            Span::styled(
                truncate(&facts.join(" · "), width.saturating_sub(5)),
                theme::dim(),
            ),
        ]));
        frame.render_widget(
            Paragraph::new(lines).style(theme::row(if selected && focused {
                RowTone::Selected
            } else if hovered {
                RowTone::Hovered
            } else {
                RowTone::Plain
            })),
            cell,
        );
        hits.add(cell, target(row.index));
    }
}

/// How many lines a session row takes: a third for the line that matched.
fn row_height(row: &Row<'_>) -> u16 {
    if row.snippet.is_some() { 3 } else { 2 }
}

/// `text` with each place `term` occurs lit in the accent, the rest dim.
fn lit(text: &str, term: Option<&str>) -> Vec<Span<'static>> {
    let Some(term) = term.filter(|term| !term.is_empty()) else {
        return vec![Span::styled(text.to_owned(), theme::dim())];
    };
    let lower = text.to_lowercase();
    if lower.len() != text.len() {
        return vec![Span::styled(text.to_owned(), theme::dim())];
    }
    let mut spans = Vec::new();
    let mut from = 0;
    for (at, _) in lower.match_indices(term) {
        spans.push(Span::styled(text[from..at].to_owned(), theme::dim()));
        spans.push(Span::styled(
            text[at..at + term.len()].to_owned(),
            Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD),
        ));
        from = at + term.len();
    }
    spans.push(Span::styled(text[from..].to_owned(), theme::dim()));
    spans
}
