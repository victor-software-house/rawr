//! Panes sidebar list, section headers, status summary, and pane rows.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use rawr_core::protocol::Pane;
use rawr_core::session::Agent;
use rawr_core::status::Status;

use super::format::{draw_bar, short_age, top_of, truncate, unique_name};
use super::{Hits, SessionPresence, put, row_at};
use crate::state::{App, Focus, Link, Target};
use crate::theme::{self, RowTone};

/// The columns at the right side of an opened pane's row that take a click
/// on its close mark.
const CLOSE_MARK: u16 = 3;

/// One line of the panes list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PaneLine {
    Header(&'static str, usize),
    Pane(usize),
    Blank,
}

/// The panes the filter lets through, one section per status, two lines a
/// pane, as Rex's own sidebar draws its tabs.
pub(super) fn panes_list(frame: &mut Frame<'_>, app: &App, list: Rect, hits: &mut Hits) {
    hits.lists.push((list, Focus::Panes));
    let visible = app.visible_panes();
    if visible.is_empty() {
        let text = if app.panes.is_empty() {
            empty_text(app).to_owned()
        } else {
            format!("No pane matches “{}”", app.filter(Focus::Panes))
        };
        put(
            frame,
            row_at(list, list.y),
            Line::styled(format!(" {text}"), theme::dim()),
        );
        return;
    }
    let mut lines: Vec<PaneLine> = Vec::new();
    let mut previous = None;
    for index in &visible {
        let Some(pane) = app.panes.get(*index) else {
            continue;
        };
        let section = section_of(pane);
        if previous != Some(section) {
            if previous.is_some() {
                lines.push(PaneLine::Blank);
            }
            let count = visible
                .iter()
                .filter_map(|other| app.panes.get(*other))
                .filter(|other| section_of(other) == section)
                .count();
            lines.push(PaneLine::Header(section, count));
            previous = Some(section);
        }
        lines.push(PaneLine::Pane(*index));
    }
    let tall = |line: &PaneLine| -> u16 {
        match line {
            PaneLine::Pane(index) => app
                .panes
                .get(*index)
                .map_or(1, |pane| pane_height(app, pane)),
            PaneLine::Header(..) | PaneLine::Blank => 1,
        }
    };
    let total: u16 = lines.iter().map(tall).sum();
    let selection = lines
        .iter()
        .position(|line| *line == PaneLine::Pane(app.pane))
        .map(|at| {
            let start: u16 = lines.iter().take(at).map(tall).sum();
            (start, start + lines.get(at).map_or(1, tall))
        });
    let skip = top_of(app.scroll_of(Focus::Panes), total, list.height, selection);
    hits.tops.push((Focus::Panes, skip));
    draw_bar(frame, app, hits, Focus::Panes, list, skip, total);
    let list = Rect {
        width: list.width.saturating_sub(u16::from(total > list.height)),
        ..list
    };
    let mut y: u16 = 0;
    for line in &lines {
        let height = tall(line);
        let top = y;
        y += height;
        if top < skip {
            continue;
        }
        let row = list.y + (top - skip);
        if row + height > list.bottom() {
            break;
        }
        let cell = Rect {
            y: row,
            height,
            ..list
        };
        match line {
            PaneLine::Pane(index) => {
                pane_row(frame, app, *index, cell);
                pane_hits(app, *index, cell, hits);
            }
            PaneLine::Header(section, count) => put(
                frame,
                cell,
                Line::from(vec![
                    Span::styled(format!(" {section}"), theme::header()),
                    Span::styled(format!("  {count}"), theme::dim()),
                ]),
            ),
            PaneLine::Blank => {}
        }
    }
}

/// What a pane's row takes a click on: its close mark, found before the row
/// it lies on, when it is an opened pane, then the row.
fn pane_hits(app: &App, index: usize, cell: Rect, hits: &mut Hits) {
    if app.panes.get(index).is_some_and(|pane| pane.opened) {
        hits.add(
            Rect {
                x: cell.right().saturating_sub(CLOSE_MARK),
                width: CLOSE_MARK.min(cell.width),
                height: 1,
                ..cell
            },
            Target::Close(index),
        );
    }
    hits.add(cell, Target::Pane(index));
}

/// The section a pane goes in: Opened when it was chosen from the search, by
/// its status, or Closed when its pane is gone.
fn section_of(pane: &Pane) -> &'static str {
    if pane.opened {
        "Opened"
    } else if pane.closed {
        "Closed"
    } else {
        theme::section(pane.status)
    }
}

pub(super) fn summary(app: &App) -> Line<'static> {
    let waiting = app
        .panes
        .iter()
        .filter(|pane| pane.status.needs_user())
        .count();
    let listed = app
        .panes
        .iter()
        .filter(|pane| app.moved_to(pane).is_none())
        .count();
    let mut spans = vec![Span::styled(format!("  {listed}"), theme::dim())];
    if waiting > 0 {
        spans.push(Span::styled(" · ", theme::dim()));
        spans.push(Span::styled(
            format!("{waiting} need you"),
            Style::new().fg(theme::WARNING),
        ));
    }
    match &app.link {
        Link::Connecting => spans.push(Span::styled(" · reading Rex…", theme::dim())),
        Link::Live => {}
        Link::Offline(_) => spans.push(Span::styled(
            " · Rex is not running",
            Style::new().fg(theme::ERROR),
        )),
        Link::Stale(_) => spans.push(Span::styled(" · stale", Style::new().fg(theme::WARNING))),
    }
    Line::from(spans)
}

pub(super) fn empty_text(app: &App) -> &'static str {
    match app.link {
        Link::Connecting => "Reading Rex…",
        Link::Offline(_) => "Rex is not running here",
        Link::Live | Link::Stale(_) => {
            "No pane has a Claude session yet; rawr setup claude records them"
        }
    }
}

/// The pane that runs a stopped pane's last session now; see
/// [`App::moved_to`].
pub(super) fn moved_to<'a>(app: &'a App, pane: &Pane) -> Option<&'a Pane> {
    app.moved_to(pane)
}

/// How many lines a pane's row takes: one for a quiet pane, which needs
/// nothing and says nothing; two for the rest, whose second line says
/// where the pane is and what its Claude says.
fn pane_height(app: &App, pane: &Pane) -> u16 {
    let quiet = matches!(pane.status, Status::Idle | Status::Stopped)
        && pane.msg.as_deref().is_none_or(str::is_empty)
        && moved_to(app, pane).is_none();
    if quiet { 1 } else { 2 }
}

/// One pane row: the glyph, the newest session's title and its age; then,
/// when the row has two lines, the Rex session and tab and what Claude
/// last said.
fn pane_row(frame: &mut Frame<'_>, app: &App, index: usize, cell: Rect) {
    let Some(pane) = app.panes.get(index) else {
        return;
    };
    let selected = index == app.pane;
    let focused = app.at() == Focus::Panes || app.out(Focus::Panes);
    let hovered = app.hover == Some(Target::Pane(index));
    let age = short_age(pane.sessions.first().and_then(|(agent, _)| agent.idle));
    let width = usize::from(cell.width);
    let mark = if pane.opened {
        usize::from(CLOSE_MARK) - 1
    } else {
        0
    };
    let room = width.saturating_sub(4 + age.chars().count() + 2 + mark);
    let title = truncate(pane.title(), room);
    let gap = room.saturating_sub(title.chars().count());
    let bar = Span::styled(
        if selected { "▌" } else { " " },
        Style::new().fg(theme::ACCENT),
    );
    let title_style = if selected {
        Style::new().add_modifier(Modifier::BOLD)
    } else if pane.status == Status::Stopped {
        theme::dim()
    } else {
        Style::new()
    };
    let mine = app.here.as_deref() == Some(pane.block_id.as_str());
    let mut place = format!("{} · {}", pane.name, pane.tab);
    if mine {
        place.push_str(" · here");
    }
    let under = match (moved_to(app, pane), &pane.msg) {
        (Some(other), _) => format!("{place} · resumed in {}", unique_name(other)),
        (None, Some(msg)) if !msg.is_empty() => format!("{place} · {msg}"),
        (None, _) => place,
    };
    let mut first = vec![
        bar.clone(),
        Span::raw(" "),
        Span::styled(
            theme::glyph(pane.status, app.frame),
            theme::status(pane.status),
        ),
        Span::raw(" "),
        Span::styled(title, title_style),
        Span::raw(" ".repeat(gap)),
        Span::styled(format!(" {age} "), theme::dim()),
    ];
    if pane.opened {
        let closing = app.hover == Some(Target::Close(index));
        first.push(Span::styled(
            "× ",
            if closing {
                Style::new().fg(theme::ACCENT)
            } else {
                theme::dim()
            },
        ));
    }
    let mut lines = vec![Line::from(first)];
    if cell.height > 1 {
        lines.push(Line::from(vec![
            bar,
            Span::raw("   "),
            Span::styled(truncate(&under, width.saturating_sub(5)), theme::dim()),
        ]));
    }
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
}

/// A session's glyph: its pane's status when a pane runs it, else whether
/// a running Claude has it open.
pub(super) fn session_glyph(
    app: &App,
    agent: &Agent,
    presence: SessionPresence,
) -> (&'static str, Style) {
    match app.running(&agent.session_id) {
        Some(index) => {
            let status = app
                .panes
                .get(index)
                .map_or(Status::Idle, |pane| pane.status);
            (theme::glyph(status, app.frame), theme::status(status))
        }
        None if presence == SessionPresence::Live => ("●", Style::new().fg(theme::WORKING)),
        None => ("○", theme::dim()),
    }
}
