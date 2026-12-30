//! Individual prompt and tool-call row layout, folding, and entry marks.

use std::mem;

use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use rawr_core::facts::{EntryRole, Outcome, Said};

use super::{Hover, entries::AGE, format::when};
use crate::{
    layouts::{Folding, Laid},
    markup, theme,
};

/// How many lines of a tool's result an open call shows.
const RESULT_LINES: usize = 12;

/// Row `row` of an entry laid out as `laid`, with what a frame draws over it:
/// the age and the fold marker before the first row, and before the rest a bar
/// when the pointer is on the entry. The marker is `▸` before a folded entry
/// that has more to show, and `▾` before an open one under the pointer.
pub(super) fn entry_row(
    item: &Said,
    laid: &Laid,
    row: usize,
    folding: Folding,
    hover: Hover,
) -> Line<'static> {
    let open = folding == Folding::Open;
    let hovered = hover == Hover::Hovered;
    let mut spans = if row == 0 {
        let age = item.at.as_deref().map_or_default(when);
        let marker = match (laid.folds, open, hovered) {
            (true, false, false) => Span::styled("▸ ", theme::dim()),
            (true, _, true) => Span::raw(if open { "▾ " } else { "▸ " }),
            _ => Span::raw("  "),
        };
        vec![
            Span::styled(
                format!("{:>7} ", age.trim_end_matches(" ago")),
                theme::dim(),
            ),
            marker,
        ]
    } else if hovered {
        vec![
            Span::styled("▏", Style::new().fg(theme::ACCENT)),
            Span::raw(" ".repeat(laid.indent.saturating_sub(1))),
        ]
    } else {
        vec![Span::raw(" ".repeat(laid.indent))]
    };
    if let Some(line) = laid.lines.get(row) {
        spans.extend(line.spans.iter().cloned());
    }
    // What a folded entry leaves out shows plain under the pointer.
    if hovered
        && laid.tail == Some(row)
        && let Some(tail) = spans.last_mut()
    {
        tail.style = Style::new();
    }
    Line::from(spans)
}

/// An entry laid out for `width` columns, open or folded.
pub(super) fn lay_out(item: &Said, folding: Folding, width: usize) -> Laid {
    let open = folding == Folding::Open;
    let (mut lead, close, style) = marks(&item.role);
    // A call whose tool reported an error shows its name in red.
    if item.result.as_ref().is_some_and(|outcome| outcome.error)
        && let Some(name) = lead.first_mut()
    {
        name.style = name.style.fg(theme::ERROR);
    }
    let lead_width = lead.iter().map(Span::width).sum::<usize>();
    // Open, a message's text starts under its mark rather than after
    // its sender, so it keeps the width of the tab.
    let hang = open && lead_width > 6 && !matches!(item.role, EntryRole::Tool { name: _ });
    let indent = if hang { AGE + 2 } else { AGE + lead_width };
    let room = width.saturating_sub(indent + close.chars().count()).max(8);
    let mut body = if hang {
        let mut body = vec![Line::default()];
        // A note whose text opens its longer text shows the longer one.
        let first = item.text.lines().next().unwrap_or_default();
        if !item
            .more
            .as_deref()
            .is_some_and(|more| more.trim_start().starts_with(first))
        {
            body.extend(body_lines(item, style, room));
        }
        body
    } else {
        body_lines(item, style, room)
    };
    let most = match item.role {
        EntryRole::Prompt | EntryRole::Reply => 3,
        EntryRole::Ended { status: _ } => 2,
        EntryRole::Message { from: _ }
        | EntryRole::Idle { from: _, how: _ }
        | EntryRole::Relayed { from: _ }
        | EntryRole::Tool { name: _ }
        | EntryRole::Command
        | EntryRole::Shell
        | EntryRole::Memory
        | EntryRole::Interrupted => 1,
    };
    let mut more = item
        .more
        .as_deref()
        .map_or_default(|more| markup::markdown(more, width.saturating_sub(indent)));
    let mut result = item
        .result
        .as_ref()
        .map_or_default(|outcome| result_lines(outcome, width.saturating_sub(indent + 3)));
    let left = if open { 0 } else { fold_body(&mut body, &mut more, &mut result, most) };
    // What a folded entry leaves out shows at its end, never cut off.
    let tail = if left > 0 { format!("  +{left}") } else { String::new() };
    let folds = left > 0 || open;
    let mut lines = Vec::new();
    let mut tail_row = None;
    let last = body.len().saturating_sub(1);
    for (index, part) in body.into_iter().enumerate() {
        let mut spans = mem::take(&mut lead);
        spans.extend(part.spans);
        // The age and the fold marker take the first row's first columns, and
        // the bar or blanks the others'.
        let room = width.saturating_sub(if index == 0 { AGE } else { indent });
        if index == last {
            let end = close.chars().count() + tail.chars().count();
            let mut line = markup::fit(&Line::from(spans), room.saturating_sub(end));
            line.spans.push(Span::styled(close, theme::dim()));
            line.spans.push(Span::styled(tail.clone(), theme::dim()));
            tail_row = Some(lines.len());
            lines.push(line);
        } else {
            lines.push(markup::fit(&Line::from(spans), room));
        }
    }
    lines.extend(more.into_iter().map(|part| Line::from(part.spans)));
    // What the tool gave back, under Claude Code's `⎿`.
    for (index, part) in result.into_iter().enumerate() {
        let mut spans = vec![Span::styled(
            if index == 0 { "⎿  " } else { "   " },
            theme::dim(),
        )];
        spans.extend(part.spans);
        lines.push(Line::from(spans));
    }
    Laid {
        lines,
        indent,
        folds,
        tail: tail_row,
    }
}

/// Collapses a folded entry's body to at most `most` lines and drops its
/// expanded detail, returning how many lines were hidden.
fn fold_body(
    body: &mut Vec<Line<'static>>,
    more: &mut Vec<Line<'static>>,
    result: &mut Vec<Line<'static>>,
    most: usize,
) -> usize {
    // Folded, blank lines between paragraphs take no row, and a one-line
    // entry runs its lines together.
    body.retain(|line| line.width() > 0);
    let left = body.len().saturating_sub(most) + more.len() + result.len();
    if most == 1 && body.len() > 1 {
        let mut joined: Vec<Span<'static>> = Vec::new();
        for (index, line) in body.drain(..).enumerate() {
            if index > 0 {
                joined.push(Span::raw(" "));
            }
            joined.extend(line.spans);
        }
        body.push(Line::from(joined));
    }
    body.truncate(most);
    more.clear();
    result.clear();
    left
}

/// A tool's result as an open call shows it: its first lines, dim, or
/// red for an error, and how many it leaves out.
fn result_lines(outcome: &Outcome, width: usize) -> Vec<Line<'static>> {
    let style = if outcome.error {
        Style::new().fg(theme::ERROR)
    } else {
        Style::new().fg(theme::QUIET)
    };
    let all: Vec<Line<'static>> = outcome
        .text
        .lines()
        .flat_map(|line| markup::wrap(&[Span::styled(line.to_owned(), style)], width))
        .collect();
    let left = all.len().saturating_sub(RESULT_LINES);
    let mut shown: Vec<Line<'static>> = all.into_iter().take(RESULT_LINES).collect();
    if left > 0 {
        shown.push(Line::styled(format!("… +{left} lines"), theme::dim()));
    }
    shown
}

/// An entry's text as Claude Code draws it, wrapped to `room` columns:
/// shell commands in its code colours, prompts and messages as markdown.
fn body_lines(item: &Said, style: Style, room: usize) -> Vec<Line<'static>> {
    let plain = |text: &str| markup::wrap(&[Span::styled(text.to_owned(), style)], room);
    let code = |text: &str| -> Vec<Line<'static>> {
        markup::code(text, "bash")
            .into_iter()
            .flat_map(|line| markup::wrap(&line.spans, room))
            .collect()
    };
    match &item.role {
        EntryRole::Tool { name } if name == "Bash" || name == "PowerShell" => code(&item.text),
        EntryRole::Shell => code(&item.text),
        EntryRole::Prompt
        | EntryRole::Reply
        | EntryRole::Message { from: _ }
        | EntryRole::Idle { from: _, how: _ }
        | EntryRole::Relayed { from: _ }
        | EntryRole::Ended { status: _ } => {
            let lines = markup::markdown(&item.text, room);
            if style == Style::new() {
                lines
            } else {
                lines
                    .into_iter()
                    .map(|line| line.patch_style(style))
                    .collect()
            }
        }
        EntryRole::Tool { name: _ }
        | EntryRole::Command
        | EntryRole::Memory
        | EntryRole::Interrupted => plain(&item.text),
    }
}

/// What Claude Code draws before and after an entry's text, and the
/// text's style.
fn marks(role: &EntryRole) -> (Vec<Span<'static>>, &'static str, Style) {
    let name = |from: &str| Span::styled(format!("@{from} "), Style::new().fg(Color::Cyan));
    match role {
        EntryRole::Prompt | EntryRole::Command => {
            (vec![Span::styled("❯ ", theme::dim())], "", Style::new())
        }
        EntryRole::Shell => (
            vec![Span::styled("! ", Style::new().fg(theme::SHELL))],
            "",
            Style::new(),
        ),
        EntryRole::Memory => (
            vec![Span::styled("# ", Style::new().fg(theme::ACCENT))],
            "",
            Style::new(),
        ),
        EntryRole::Ended { status } => {
            let tone = match status.as_str() {
                "completed" => Style::new().fg(theme::WORKING),
                "failed" => Style::new().fg(theme::ERROR),
                "killed" => Style::new().fg(theme::WARNING),
                _ => Style::new(),
            };
            (
                vec![Span::styled("⏺ ", tone)],
                "",
                Style::new().fg(theme::QUIET),
            )
        }
        EntryRole::Message { from } => (vec![name(from)], "", Style::new()),
        EntryRole::Idle { from, how } => {
            let tone = match how.as_str() {
                "failed" => Style::new().fg(theme::ERROR),
                "was interrupted" => Style::new().fg(theme::WARNING),
                _ => Style::new().fg(theme::WORKING),
            };
            (
                vec![
                    Span::styled("⏺ ", tone),
                    name(from),
                    Span::styled(format!("{how} · "), theme::dim()),
                ],
                "",
                theme::dim(),
            )
        }
        EntryRole::Relayed { from } => (
            vec![
                Span::styled("← ", Style::new().fg(theme::ACCENT)),
                Span::styled(format!("{from}: "), theme::dim()),
            ],
            "",
            Style::new(),
        ),
        EntryRole::Interrupted => (Vec::new(), "", theme::dim()),
        EntryRole::Reply => (vec![Span::raw("⏺ ")], "", Style::new()),
        EntryRole::Tool { name } => (
            vec![
                Span::styled(name.clone(), Style::new().add_modifier(Modifier::BOLD)),
                Span::styled("(", theme::dim()),
            ],
            ")",
            Style::new(),
        ),
    }
}
