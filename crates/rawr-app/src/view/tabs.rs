//! Tab bar rendering and session-tab body selection (Overview, Prompts,
//! Activity, and Files).

use std::mem;

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use rawr_core::facts::List;
use rawr_core::session::Agent;
use rawr_core::status::Status;

use super::entries::{Source, UNSEARCHED, said};
use super::files::files;
use super::format::{Rows, thousands, top_of, truncate, when, wrap};
use super::{Completeness, Hits, put};
use crate::history::{History, Reach};
use crate::layouts::Layouts;
use crate::state::{Anchor, App, Focus, Seek, Tab, Target};
use crate::theme;

/// How many entries a list has: in the whole transcript, or in the part read
/// so far with a `+` while the rest is still being read.
fn counted(total: usize, completeness: Completeness) -> String {
    let plus = match completeness {
        Completeness::Partial => "+",
        Completeness::Complete => "",
    };
    format!("{total}{plus}")
}

/// The tab bar: each tab's name and how many rows it holds.
pub(super) fn tabs(
    frame: &mut Frame<'_>,
    app: &App,
    area: Rect,
    history: Option<&History>,
    hits: &mut Hits,
) {
    let counts = history.map(History::counts);
    let mut x = area.x;
    for tab in Tab::ALL {
        let count = counts.map(|(counts, partial)| {
            let completeness = if partial {
                Completeness::Partial
            } else {
                Completeness::Complete
            };
            match tab {
                Tab::Overview => None,
                Tab::Prompts => Some(counted(counts.log, completeness)),
                Tab::Activity => Some(counted(counts.activity, completeness)),
                Tab::Files => Some(counts.files.to_string()),
            }
        });
        let text = count.flatten().map_or_else(
            || format!(" {} ", tab.name()),
            |count| format!(" {} {count} ", tab.name()),
        );
        let width = u16::try_from(text.chars().count())
            .unwrap_or(0)
            .min(area.right().saturating_sub(x));
        if width == 0 {
            break;
        }
        let cell = Rect { x, width, ..area };
        let current = tab == app.tab;
        let hovered = app.hover == Some(Target::Tab(tab));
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
        hits.add(cell, Target::Tab(tab));
        x += width + 1;
    }
    // The newest lines show first; the counts grow as the older ones come.
    if counts.is_some_and(|(_, partial)| partial) {
        let text = "reading older lines…";
        let width = u16::try_from(text.chars().count()).unwrap_or(0);
        if x + width <= area.right() {
            let cell = Rect {
                x: area.right() - width,
                width,
                ..area
            };
            put(frame, cell, Line::styled(text, theme::dim()));
        }
    }
}

/// What the session column's current tab shows.
pub(super) struct Body {
    /// The lines to draw, from line `offset` of them on.
    pub(super) lines: Vec<Line<'static>>,
    pub(super) offset: u16,
    /// The scrollbar's position and length: the lines of the whole tab, with
    /// the entries not held counted in.
    pub(super) bar: (usize, usize),
    /// The first line of the tab on screen.
    pub(super) top: u16,
    /// The entry that line belongs to, when the tab lists entries.
    pub(super) anchor: Option<Anchor>,
    /// Where the view stands among the entries held, when the tab lists them.
    pub(super) reach: Option<Reach>,
    /// What the frame found at the place the scrollbar's thumb asked for.
    pub(super) seek: Option<Seek>,
    /// Which line holds the pull requests.
    pub(super) prs_at: Option<usize>,
    /// Which lines take a click.
    pub(super) rows: Rows,
}

/// The current tab's lines, scrolled to `height` lines of room.
#[expect(
    clippy::too_many_lines,
    reason = "draws each of the session column's tabs in one pass"
)]
pub(super) fn tab_lines(
    app: &App,
    layouts: &mut Layouts,
    agent: &Agent,
    history: &History,
    width: usize,
    height: u16,
) -> Body {
    let facts = &history.facts;
    let cwd = agent.cwd.as_str();
    let filter = app.filter(Focus::Session);
    let open = app.open.get(&agent.transcript);
    let mut lines = Vec::new();
    let mut rows = Rows::new();
    let mut prs_at = None;
    // Where the view stands among the held entries even when none is shown, and
    // whether a filter ended the loading of older ones.
    let mut reach = None;
    let mut unsearched = false;
    match app.tab {
        Tab::Overview => {
            let mut first = Vec::new();
            if let Some(model) = &facts.model {
                first.push(model.trim_start_matches("claude-").to_owned());
            }
            if let Some(branch) = &facts.branch {
                first.push(format!("on {branch}"));
            }
            first.push(format!("{} prompts", facts.prompts));
            first.push(format!("{} replies", facts.replies));
            if facts.output_tokens > 0 {
                first.push(format!("{} tokens out", thousands(facts.output_tokens)));
            }
            if facts.agents > 0 {
                first.push(format!("{} sub-agents", facts.agents));
            }
            // The facts wrap between parts rather than lose the last ones.
            let mut line = String::new();
            for part in first {
                if !line.is_empty() && line.chars().count() + 3 + part.chars().count() > width {
                    lines.push(Line::raw(mem::take(&mut line)));
                }
                if !line.is_empty() {
                    line.push_str(" · ");
                }
                line.push_str(&truncate(&part, width));
            }
            lines.push(Line::raw(line));
            if let (Some(started), Some(last)) = (&facts.started, &facts.last) {
                lines.push(Line::styled(
                    format!("started {} · active {}", when(started), when(last)),
                    theme::dim(),
                ));
            }
            if !facts.tasks.is_empty() {
                let done = facts
                    .tasks
                    .iter()
                    .filter(|task| task.status == "completed")
                    .count();
                lines.push(Line::default());
                lines.push(Line::from(vec![
                    Span::styled("Tasks", theme::header()),
                    Span::styled(format!("  {done} of {}", facts.tasks.len()), theme::dim()),
                ]));
                for task in &facts.tasks {
                    let (glyph, glyph_style, text) = match task.status.as_str() {
                        "completed" => ("✔", Style::new().fg(theme::ACCENT), theme::dim()),
                        "in_progress" => (
                            theme::glyph(Status::Working, app.frame),
                            theme::status(Status::Working),
                            Style::new(),
                        ),
                        _ => ("○", theme::dim(), Style::new()),
                    };
                    lines.push(Line::from(vec![
                        Span::raw("  "),
                        Span::styled(glyph, glyph_style),
                        Span::raw(" "),
                        Span::styled(truncate(&task.subject, width.saturating_sub(5)), text),
                    ]));
                }
            }
            if !facts.prs.is_empty() {
                lines.push(Line::default());
                lines.push(Line::default());
                prs_at = Some(lines.len() - 1);
            }
            if let Some(prompt) = &facts.last_prompt {
                lines.push(Line::default());
                lines.push(Line::styled("Last prompt", theme::header()));
                for part in wrap(prompt, width.saturating_sub(2), 6) {
                    lines.push(Line::raw(format!("  {part}")));
                }
            }
        }
        Tab::Prompts | Tab::Activity => {
            let list = if app.tab == Tab::Prompts {
                List::Log
            } else {
                List::Activity
            };
            let source = Source {
                list,
                entries: facts.entries(list),
                shape: history.shape(list),
                unsearched: !filter.is_empty() && history.unsearched(list),
            };
            unsearched = source.unsearched;
            let entries = said(app, layouts, open, source, width, height);
            reach = entries.reach;
            if entries.total > 0 {
                return Body {
                    lines: entries.lines,
                    offset: 0,
                    bar: entries.bar,
                    top: entries.top,
                    anchor: entries.anchor,
                    reach: entries.reach,
                    seek: entries.seek,
                    prs_at: None,
                    rows: entries.rows,
                };
            }
        }
        Tab::Files => files(&mut lines, &mut rows, app, facts, cwd, width),
    }
    if lines.is_empty() {
        let text = if filter.is_empty() {
            "Nothing yet".to_owned()
        } else {
            format!("Nothing matches “{filter}”")
        };
        lines.push(Line::styled(text, theme::dim()));
        if unsearched {
            lines.push(Line::styled(UNSEARCHED, theme::dim()));
        }
    }
    let total = lines.len();
    let top = top_of(
        app.scroll_of(Focus::Session),
        u16::try_from(total).unwrap_or(u16::MAX),
        height,
        None,
    );
    Body {
        lines,
        offset: top,
        bar: (usize::from(top), total),
        top,
        anchor: None,
        reach,
        seek: None,
        prs_at,
        rows,
    }
}
