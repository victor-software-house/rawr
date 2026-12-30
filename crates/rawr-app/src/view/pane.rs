//! Selected pane header, folding animation, peek overlay, and tabbed session
//! body.

use ratatui::{
    Frame,
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::Paragraph,
};
use rawr_core::{protocol::Pane, session::Agent};

use super::{
    HitLayer, Hits, SLACK, Shown,
    format::{action, draw_bar, pill, pr_links, truncate, unique_name},
    mix, pad,
    panes::{empty_text, moved_to},
    paste, put, row_at, rule, scratch,
    sessions::session_list,
    tabs::{tab_lines, tabs},
};
use crate::{
    history::History,
    layouts::Layouts,
    state::{App, Button, Focus},
    theme,
};

/// The selected pane and the session it shows: where the pane is and what
/// its Claude says, its sessions when it has more than one, then the
/// session's title, the actions, and a tab of its tasks and pull requests,
/// its prompts, its tool calls, or the files it touched. While the session's
/// list is off its top, the header folds into one row.
pub(super) fn pane_view(
    frame: &mut Frame<'_>,
    app: &App,
    layouts: &mut Layouts,
    area: Rect,
    shown: Shown<'_>,
    hits: &mut Hits,
) {
    // The pane, unless the session shown is a search hit.
    let pane = app.selected().filter(|_| app.view.focus != Focus::Search);
    let fold = shown.map_or(0.0, |_| app.folded());
    let tabs_at = match shown {
        Some(shown) if fold > 0.0 => folding(frame, app, area, pane, (shown, fold), hits),
        Some(_) | None => head(frame, app, area, pane, shown, hits),
    };
    let (Some(tabs_at), Some((agent, history))) = (tabs_at, shown) else {
        return;
    };
    tabbed(frame, app, layouts, area, tabs_at, (agent, history), hits);
    // While the pointer is on the folded row, the whole header slides down
    // over the list.
    if fold >= 1.0
        && let Some(out) = app.peeked()
    {
        peek(frame, app, area, pane, ((agent, history), out), hits);
    }
}

/// The rows of the header above the tabs: the pane, its status, its
/// sessions when it has more than one, then the session's title, the actions.
/// Returns the row the tabs go in, or none when there is nothing more to draw.
#[expect(
    clippy::too_many_lines,
    reason = "draws the pane's header and sessions in one pass over the area"
)]
fn head(
    frame: &mut Frame<'_>,
    app: &App,
    area: Rect,
    pane: Option<&Pane>,
    shown: Shown<'_>,
    hits: &mut Hits,
) -> Option<u16> {
    let inner = pad(area, 1, 0);
    let width = usize::from(inner.width);
    let bottom = inner.bottom();
    let mut y = inner.y;
    if let Some(pane) = pane {
        if bottom.saturating_sub(y) < 3 {
            return None;
        }
        let mut place = vec![Span::styled(
            pane.name.clone(),
            Style::new().add_modifier(Modifier::BOLD),
        )];
        if !pane.tab.is_empty() {
            place.push(Span::styled(format!(" · {}", pane.tab), theme::dim()));
        }
        if app.here.as_deref() == Some(pane.block_id.as_str()) {
            place.push(Span::styled(" · here", theme::dim()));
        }
        put(frame, row_at(inner, y), Line::from(place));
        let mut status = vec![
            pill(pane.status, app.frame),
            Span::styled(
                pane.progress
                    .map_or_default(|percent| format!(" {percent}%")),
                theme::status(pane.status),
            ),
        ];
        if let Some(other) = moved_to(app, pane) {
            status.push(Span::styled(
                format!("   its session was resumed in {}", unique_name(other)),
                theme::dim(),
            ));
        } else if let Some(msg) = pane.msg.as_deref().filter(|msg| !msg.is_empty()) {
            status.push(Span::styled(
                format!("   {}", truncate(msg, width.saturating_sub(24))),
                theme::dim(),
            ));
        }
        put(frame, row_at(inner, y + 1), Line::from(status));
        y += 3;
        if app.lists_sessions() {
            let room = Rect {
                y,
                height: bottom.saturating_sub(y),
                ..area
            };
            y += session_list(frame, app, room, pane, hits) + 1;
        }
    }
    let (agent, _) = match shown {
        Some(shown) if bottom.saturating_sub(y) >= 8 => shown,
        Some(_) => return None,
        None => {
            let text = if app.panes.is_empty() { empty_text(app) } else { "No session selected" };
            put(
                frame,
                row_at(inner, y),
                Line::styled(text.to_owned(), theme::dim()),
            );
            return None;
        }
    };
    put(
        frame,
        row_at(inner, y),
        Line::styled(
            truncate(&agent.title, width),
            Style::new().add_modifier(Modifier::BOLD),
        ),
    );
    let id = agent.session_id.get(..8).unwrap_or(&agent.session_id);
    put(
        frame,
        row_at(inner, y + 1),
        Line::styled(
            truncate(&format!("{} · {id}", agent.short_cwd()), width),
            theme::dim(),
        ),
    );
    y += 2;
    let live = app
        .selected()
        .and_then(|pane| {
            pane.sessions
                .iter()
                .find(|(other, _)| other.session_id == agent.session_id)
        })
        .is_some_and(|(_, live)| *live);
    let running = app.running(&agent.session_id);
    // The pane's own live session says nothing the pane has not said.
    let status = match running.and_then(|index| app.panes.get(index).map(|pane| (index, pane))) {
        Some((index, _)) if pane.is_some() && index == app.pane => None,
        Some((_, other)) => Some(Line::from(vec![
            pill(other.status, app.frame),
            Span::styled(format!("  in {}", unique_name(other)), theme::dim()),
        ])),
        None if live => Some(Line::styled(
            "● running in a pane rawr has not recorded",
            theme::dim(),
        )),
        None => Some(Line::styled("○ resumable", theme::dim())),
    };
    if let Some(status) = status {
        put(frame, row_at(inner, y), status);
        y += 1;
    }
    y += 1;
    let actions = row_at(inner, y);
    let mut x = actions.x;
    if !app.is_stand_in() && pane.is_some_and(|pane| !pane.closed) {
        let width = 16.min(actions.width);
        action(
            frame,
            app,
            Rect {
                x,
                width,
                ..actions
            },
            (Button::GoTo, "g", "Go to pane"),
            hits,
        );
        x += width + 2;
    }
    if !live && x + 13 <= actions.right() {
        action(
            frame,
            app,
            Rect {
                x,
                width: 13,
                ..actions
            },
            (Button::Resume, "r", "Resume"),
            hits,
        );
    }
    y += 2;
    hits.header = Some(y - inner.y);
    Some(y)
}

/// The header while it folds or unfolds, `fold` of the way to one row, or
/// stays folded. Returns the row the tabs go in.
fn folding(
    frame: &mut Frame<'_>,
    app: &App,
    area: Rect,
    pane: Option<&Pane>,
    (shown, fold): ((&Agent, Option<&History>), f32),
    hits: &mut Hits,
) -> Option<u16> {
    let inner = pad(area, 1, 0);
    if inner.height < 4 {
        None
    } else if fold >= 1.0 {
        stub(frame, app, area, pane, shown.0, hits);
        Some(inner.y + 1)
    } else {
        // Between, the whole header is drawn and cut at the rows the fold has
        // reached, so its rows slide with its bottom border.
        let mut rows = None;
        hits.within(HitLayer::Inline, |hits| {
            let mut tabs_at = None;
            let cells = scratch(area.right(), area.bottom(), |screen| {
                tabs_at = head(screen, app, area, pane, Some(shown), hits);
            });
            let height = tabs_at.map_or(0, |at| mix(at - inner.y, 1, fold).min(inner.height));
            rows = tabs_at.map(|_| height);
            let visible = Rect {
                y: inner.y,
                height,
                ..area
            };
            paste(frame.buffer_mut(), &cells, visible);
            visible
        });
        rows.map(|rows| inner.y + rows)
    }
}

/// The whole header and the tabs, drawn `out` of the way down over the top of
/// the list and cut at their moving bottom border, so the list does not move.
/// What lies under them takes no click, and they take their own.
fn peek(
    frame: &mut Frame<'_>,
    app: &App,
    area: Rect,
    pane: Option<&Pane>,
    ((agent, history), out): ((&Agent, Option<&History>), f32),
    hits: &mut Hits,
) {
    let inner = pad(area, 1, 0);
    hits.peek = Some(Rect {
        height: (app.header_rows() + 2 + SLACK).min(area.height),
        ..area
    });
    hits.within(HitLayer::Overlay, |hits| {
        let mut rows = 0;
        let cells = scratch(area.right(), area.bottom(), |screen| {
            if let Some(y) = head(screen, app, area, pane, Some((agent, history)), hits) {
                tabs(screen, app, row_at(inner, y), history, hits);
                rule(screen, row_at(area, y + 1), theme::line());
                rows = y + 2 - area.y;
            }
        });
        let visible = Rect {
            height: mix(0, rows, out).min(area.height),
            ..area
        };
        paste(frame.buffer_mut(), &cells, visible);
        visible
    });
}

/// The folded header: the pane's status and name, and the session's title.
fn stub(
    frame: &mut Frame<'_>,
    app: &App,
    area: Rect,
    pane: Option<&Pane>,
    agent: &Agent,
    hits: &mut Hits,
) {
    let inner = pad(area, 1, 0);
    let mut spans = Vec::new();
    let mut used = 0;
    if let Some(pane) = pane {
        let status = pill(pane.status, app.frame);
        let name = format!("  {}", pane.name);
        used = status.width() + name.chars().count() + 3;
        spans.push(status);
        spans.push(Span::styled(
            name,
            Style::new().add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(" · ", theme::dim()));
    }
    spans.push(Span::raw(truncate(
        &agent.title,
        usize::from(inner.width).saturating_sub(used),
    )));
    put(frame, row_at(inner, inner.y), Line::from(spans));
    hits.folded = Some(row_at(area, inner.y));
}

/// The tabs under the header at row `y`, and the tab's list below them.
fn tabbed(
    frame: &mut Frame<'_>,
    app: &App,
    layouts: &mut Layouts,
    area: Rect,
    y: u16,
    (agent, history): (&Agent, Option<&History>),
    hits: &mut Hits,
) {
    let inner = pad(area, 1, 0);
    let bottom = inner.bottom();
    tabs(frame, app, row_at(inner, y), history, hits);
    rule(frame, row_at(area, y + 1), theme::line());
    let content = Rect {
        y: y + 2,
        height: bottom.saturating_sub(y + 2),
        ..inner
    };
    let Some(history) = history else {
        put(
            frame,
            row_at(content, content.y),
            Line::styled("reading the transcript…", theme::dim()),
        );
        return;
    };
    let facts = &history.facts;
    // The text leaves the scrollbar's columns free, so it keeps its width
    // as the tab grows past the screen.
    let text = Rect {
        width: content.width.saturating_sub(2),
        ..content
    };
    layouts.show(&agent.transcript, usize::from(text.width));
    let body = tab_lines(
        app,
        layouts,
        agent,
        history,
        usize::from(text.width),
        content.height,
    );
    hits.lists.push((content, Focus::Session));
    let skip = body.top;
    hits.tops.push((Focus::Session, skip));
    hits.anchor = body.anchor;
    hits.reach = body.reach;
    hits.seek = body.seek;
    let prs_at = body.prs_at;
    for (at, span, target) in body.rows {
        if let Some(row) = u16::try_from(at)
            .ok()
            .and_then(|at| at.checked_sub(skip))
            .filter(|row| *row < text.height)
        {
            let mut cell = row_at(text, text.y + row);
            if let Some((from, to)) = span {
                let from = u16::try_from(from).unwrap_or(u16::MAX).min(cell.width);
                let to = u16::try_from(to).unwrap_or(u16::MAX).min(cell.width);
                cell.x += from;
                cell.width = to.saturating_sub(from);
            }
            hits.add(cell, target);
        }
    }
    draw_bar(
        frame,
        app,
        hits,
        Focus::Session,
        content,
        body.bar.0,
        body.bar.1,
    );
    frame.render_widget(
        Paragraph::new(body.lines)
            .style(Style::new().fg(theme::TEXT))
            .scroll((body.offset, 0)),
        text,
    );
    if let Some(at) = prs_at.and_then(|at| u16::try_from(at).ok())
        && at >= skip
        && at - skip < text.height
    {
        pr_links(
            frame.buffer_mut(),
            row_at(text, text.y + at - skip),
            &facts.prs,
        );
    }
}
