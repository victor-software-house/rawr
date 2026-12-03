//! Rails and single-column window arrangements, column headers, folded rails,
//! and breadcrumb chrome.

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::format::truncate;
use super::panes::{session_glyph, summary};
use super::{Hits, SLACK, SLIDE, SessionPresence, Shown, below, put, row_at, rule, shift, view};
use crate::layouts::Layouts;
use crate::state::{App, Drag, FULL, Focus, Grip, RAIL, Tab, Target};
use crate::theme::{self, RowTone};

/// Each column's width when `focus` has settled, of `total` columns.
pub(super) fn rails(
    frame: &mut Frame<'_>,
    app: &App,
    layouts: &mut Layouts,
    area: Rect,
    shown: Shown<'_>,
    hits: &mut Hits,
) {
    let [mut a, mut b] = app.layout();
    // The rail the panes fold to, before a drawer widens it.
    let folded = Rect { width: a, ..area };
    // A drawn-out panes column pushes the pane aside rather than covering
    // it, so the pane stays in sight.
    let drawn = app
        .drawn()
        .filter(|(column, _)| *column == Focus::Panes && a < FULL);
    if let Some((column, out)) = drawn {
        let full = app.drawer_full(column).max(a);
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            clippy::cast_sign_loss,
            reason = "the value is rounded and floored at zero, and lies between two u16 values"
        )]
        let wide = (f32::from(a) + (f32::from(full) - f32::from(a)) * out)
            .round()
            .max(0.0) as u16;
        let total = a + b;
        a = wide.min(total.saturating_sub(RAIL));
        b = total - a;
    }
    let [first, divider, second] = Layout::horizontal([
        Constraint::Length(a),
        Constraint::Length(1),
        Constraint::Length(b),
    ])
    .areas(area);
    let rects = [first, second];
    // The divider moves while the panes are drawn in full; the pane takes
    // what is left.
    let grip = (first.width >= FULL).then_some(Grip {
        column: Focus::Panes,
        anchor: first.x,
        rightward: true,
    });
    divider_line(frame, app, divider, grip, hits);
    for (column, rect) in Focus::COLUMNS.into_iter().zip(rects) {
        if rect.width == 0 || rect.height < 3 {
            continue;
        }
        if rect.width < FULL {
            rail(frame, app, column, rect, shown, hits);
        } else {
            header(frame, app, column, rect, hits);
            view(frame, app, layouts, column, below(rect, 2), shown, hits);
        }
    }
    // A drawer that has shut keeps its area a moment, so a pointer that
    // slipped out can bring it back. The area runs the screen's height, so
    // a pointer that leaves past the top or the bottom keeps it too.
    if let Some(column) = app.drawer.map(|drawer| drawer.column)
        && column == Focus::Panes
        && folded.width < FULL
    {
        let keep = keep_area(app, area, folded, column);
        hits.keep = Some(Rect {
            y: 0,
            height: hits.height,
            ..keep
        });
        hits.drawer_rail = Some(folded);
    }
}

/// Where the pointer keeps the drawer of `column` out: the open drawer's
/// area and a little past its border, whatever the animation has drawn, so a
/// pointer that was in it stays in it as it shuts.
fn keep_area(app: &App, area: Rect, rail: Rect, column: Focus) -> Rect {
    let reach = app.drawer_full(column) + 1 + SLACK;
    if column.column() < app.lead().column() {
        Rect {
            width: reach.min(area.right().saturating_sub(rail.x)),
            ..rail
        }
    } else {
        let x = rail.right().saturating_sub(reach).max(area.x);
        Rect {
            x,
            width: rail.right() - x,
            ..rail
        }
    }
}

/// A column's divider: a thin rule, which lights while hovered or dragged
/// when `grip` lets it move.
fn divider_line(frame: &mut Frame<'_>, app: &App, area: Rect, grip: Option<Grip>, hits: &mut Hits) {
    let lit = grip.is_some_and(|grip| {
        matches!(app.dragging, Some(Drag::Divider(held)) if held.column == grip.column)
            || app.hover == Some(Target::Divider(grip))
    });
    let (glyph, style) = if lit {
        ("┃", Style::new().fg(theme::ACCENT))
    } else {
        ("│", theme::line())
    };
    let lines: Vec<Line<'static>> = (0..area.height)
        .map(|_| Line::styled(glyph, style))
        .collect();
    frame.render_widget(Paragraph::new(lines), area);
    if let Some(grip) = grip {
        // Before the rows, so the divider's own column always takes the drag.
        hits.targets.insert(0, (area, Target::Divider(grip)));
    }
}

/// A column's name, its key, and what it holds, over a rule that lights
/// when the column has focus.
fn header(frame: &mut Frame<'_>, app: &App, column: Focus, area: Rect, hits: &mut Hits) {
    let focused = app.at().column() == column.column();
    let hovered = app.hover == Some(Target::Column(column));
    let (key, name) = names(column);
    let key_style = if focused {
        Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)
    } else {
        theme::dim()
    };
    let name_style = if focused {
        Style::new().add_modifier(Modifier::BOLD)
    } else if hovered {
        Style::new()
    } else {
        theme::dim()
    };
    let mut spans = vec![
        Span::styled(format!(" {key} "), key_style),
        Span::styled(name, name_style),
    ];
    if column == Focus::Panes {
        spans.extend(summary(app).spans);
    }
    // The pane's header shows the filter of whichever of its parts has
    // focus, and none while the panes do.
    let filter = match (column, app.at()) {
        (Focus::Panes, _) => app.filter(Focus::Panes),
        (_, at @ (Focus::Sessions | Focus::Session)) => app.filter(at),
        _ => "",
    };
    if !filter.is_empty() {
        spans.push(Span::styled(
            format!("  / {filter}"),
            Style::new().fg(theme::ACCENT),
        ));
    }
    let top = row_at(area, area.y);
    put(frame, top, Line::from(spans));
    rule(
        frame,
        row_at(area, area.y + 1),
        if focused {
            Style::new().fg(theme::ACCENT)
        } else {
            theme::line()
        },
    );
    hits.add(top, Target::Column(column));
}

const fn names(column: Focus) -> (&'static str, &'static str) {
    match column {
        Focus::Panes | Focus::Search => ("1", "Panes"),
        Focus::Sessions | Focus::Session => ("2", "Pane"),
    }
}

/// A folded column, which draws out while the pointer is on it.
fn rail(
    frame: &mut Frame<'_>,
    app: &App,
    column: Focus,
    area: Rect,
    shown: Shown<'_>,
    hits: &mut Hits,
) {
    rail_view(frame, app, column, area, shown, hits);
    hits.rails.push((area, column));
}

/// A folded column's face: its key, then a glyph per row, or the
/// session's tabs. A click on a row selects it; anywhere else focuses the
/// column.
#[expect(
    clippy::too_many_lines,
    reason = "draws a folded column's face for each of the three columns in one pass"
)]
fn rail_view(
    frame: &mut Frame<'_>,
    app: &App,
    column: Focus,
    area: Rect,
    shown: Shown<'_>,
    hits: &mut Hits,
) {
    let hovered = app.hover == Some(Target::Column(column));
    let (key, _) = names(column);
    put(
        frame,
        row_at(area, area.y),
        Line::styled(
            format!(" {key}"),
            if hovered {
                Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)
            } else {
                theme::dim()
            },
        ),
    );
    rule(frame, row_at(area, area.y + 1), theme::line());
    let list = below(area, 2);
    let height = usize::from(list.height);
    let mut counter = None;
    let glyphs: Vec<(Target, bool, Span<'static>)> = match column {
        Focus::Panes | Focus::Search => app
            .visible_panes()
            .into_iter()
            .filter_map(|index| {
                let pane = app.panes.get(index)?;
                Some((
                    Target::Pane(index),
                    index == app.pane,
                    Span::styled(
                        theme::glyph(pane.status, app.frame),
                        theme::status(pane.status),
                    ),
                ))
            })
            .collect(),
        Focus::Sessions => app
            .visible_sessions()
            .into_iter()
            .filter_map(|index| {
                let (agent, live) = app.selected()?.sessions.get(index)?;
                let presence = if *live {
                    SessionPresence::Live
                } else {
                    SessionPresence::Stopped
                };
                let (glyph, style) = session_glyph(app, agent, presence);
                Some((
                    Target::Session(index),
                    index == app.session,
                    Span::styled(glyph, style),
                ))
            })
            .collect(),
        Focus::Session => {
            let rows: Vec<(Target, bool, Span<'static>)> = Tab::ALL
                .iter()
                .map(|tab| {
                    let style = if *tab == app.tab {
                        Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD)
                    } else {
                        theme::dim()
                    };
                    (
                        Target::Tab(*tab),
                        *tab == app.tab,
                        Span::styled(tab.name().get(..1).unwrap_or_default().to_owned(), style),
                    )
                })
                .collect();
            if let Some((_, Some(history))) = shown
                && let facts = &history.facts
                && !facts.tasks.is_empty()
            {
                let done = facts
                    .tasks
                    .iter()
                    .filter(|task| task.status == "completed")
                    .count();
                counter = Some(format!("{done}/{}", facts.tasks.len()));
            }
            rows
        }
    };
    let selected = glyphs.iter().position(|(_, on, _)| *on).unwrap_or(0);
    let skip = selected.saturating_sub(height.saturating_sub(1));
    for (offset, (target, on, glyph)) in glyphs.into_iter().skip(skip).take(height).enumerate() {
        let cell = row_at(list, list.y + u16::try_from(offset).unwrap_or(0));
        let hovered = app.hover == Some(target);
        frame.render_widget(
            Paragraph::new(Line::from(vec![
                Span::styled(if on { "▌" } else { " " }, Style::new().fg(theme::ACCENT)),
                Span::raw(" "),
                glyph,
            ]))
            .style(theme::row(if hovered {
                RowTone::Hovered
            } else {
                RowTone::Plain
            })),
            cell,
        );
        hits.add(cell, target);
    }
    // The tasks done, under the tabs, across the rail's whole width.
    if let Some(counter) = counter {
        let y = list.y + u16::try_from(Tab::ALL.len() + 1).unwrap_or(0);
        if y < list.bottom() {
            let text = if counter.chars().count() < usize::from(area.width) {
                counter
            } else {
                counter.split('/').next().unwrap_or_default().to_owned()
            };
            put(
                frame,
                row_at(list, y),
                Line::styled(format!(" {text}"), theme::dim()),
            );
        }
    }
    hits.add(area, Target::Column(column));
}

pub(super) fn single(
    frame: &mut Frame<'_>,
    app: &App,
    layouts: &mut Layouts,
    area: Rect,
    shown: Shown<'_>,
    hits: &mut Hits,
) {
    if area.height < 4 {
        return;
    }
    crumbs(frame, app, row_at(area, area.y), hits);
    rule(frame, row_at(area, area.y + 1), theme::line());
    let body = below(area, 2);
    let at = app.at();
    view(frame, app, layouts, at, body, shown, hits);
    // The view slides in from the side it came from: deeper from the right,
    // back from the left.
    if let Some(was) = app.moved.map(|moved| moved.was)
        && was.column() != at.column()
    {
        let sign: f32 = if at.column() > was.column() {
            1.0
        } else {
            -1.0
        };
        #[expect(
            clippy::as_conversions,
            clippy::cast_possible_truncation,
            reason = "the value is rounded and lies within the slide, a few columns"
        )]
        let by = ((1.0 - app.progress()) * SLIDE * sign).round() as i32;
        shift(frame.buffer_mut(), body, by);
    }
}

/// The path to the view: each column's key and what it shows, the current
/// one raised. A click goes back to any of them.
fn crumbs(frame: &mut Frame<'_>, app: &App, area: Rect, hits: &mut Hits) {
    let pane = app
        .selected()
        .map(|pane| format!("{} · {}", pane.name, pane.tab));
    let session = app.current().map(|agent| agent.title.clone());
    let pane_and_session = match (pane, session) {
        (Some(pane), Some(session)) => format!("{pane} · {session}"),
        (Some(name), None) | (None, Some(name)) => name,
        (None, None) => "Pane".to_owned(),
    };
    let parts = [
        (Focus::Panes, "1", "Panes".to_owned()),
        (Focus::Session, "2", pane_and_session),
    ];
    let mut x = area.x;
    for (index, (column, key, name)) in parts.into_iter().enumerate() {
        if index > 0 {
            let gap = Rect {
                x,
                width: 3.min(area.right().saturating_sub(x)),
                ..area
            };
            put(frame, gap, Line::styled(" › ", theme::dim()));
            x += gap.width;
        }
        let current = app.at().column() == column.column();
        let hovered = app.hover == Some(Target::Column(column));
        let text = format!(" {key} {} ", truncate(&name, 60));
        let width = u16::try_from(text.chars().count())
            .unwrap_or(0)
            .min(area.right().saturating_sub(x));
        if width == 0 {
            break;
        }
        let cell = Rect { x, width, ..area };
        let style = if current {
            theme::raised()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else if hovered {
            theme::hover()
        } else {
            theme::dim()
        };
        put(frame, cell, Line::styled(text, style));
        hits.add(cell, Target::Column(column));
        x += width;
    }
    let rest = Rect {
        x,
        width: area.right().saturating_sub(x),
        ..area
    };
    if app.at() == Focus::Panes && rest.width > 8 {
        put(frame, rest, summary(app));
    }
}
