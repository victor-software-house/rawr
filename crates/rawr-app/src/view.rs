//! How the app looks: three columns, every pane, the selected pane's
//! sessions, and one session. The focused column takes the width it needs
//! and the others fold to rails, or, in the single arrangement, one column
//! fills the screen under a path back. Drawing reads the state and writes
//! cells, and records where each thing that takes a click landed, so a
//! click never disagrees with the screen.

mod chrome;
mod entries;
mod entry_layout;
mod files;
mod format;
mod overlay;
mod pane;
mod panes;
mod sessions;
mod tabs;

use std::mem;
#[cfg(test)]
use std::ops::Range;

use chrome::{rails, single};
#[cfg(test)]
use entries::{Placed, Source, said, seek_byte, seek_line, within};
use overlay::{help, search_box, search_overlay};
use pane::pane_view;
use panes::panes_list;
use ratatui::backend::TestBackend;
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::{Constraint, Layout, Position, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::Paragraph;
use ratatui::{Frame, Terminal};
#[cfg(test)]
use rawr_core::facts::{EntryId, EntryRole, Facts, List, Outcome, Said};
#[cfg(test)]
use rawr_core::protocol::Pane;
use rawr_core::session::Agent;
#[cfg(test)]
use rawr_core::status::Status;

#[cfg(test)]
use crate::history::{Gaps, Shape};
use crate::history::{History, Reach};
use crate::layouts::Layouts;
use crate::scrollbar::Track;
use crate::state::{Anchor, App, Arrangement, Focus, Seek, Target, Under};
#[cfg(test)]
use crate::state::{Button, Tab};

/// How many columns past a drawer's border the pointer may go before the
/// drawer shuts.
const SLACK: u16 = 2;

/// How many columns a view slides in from in the single arrangement.
const SLIDE: f32 = 10.0;

/// Where the last frame put each thing that takes a click, and which list
/// each area scrolls.
#[derive(Debug, Default)]
pub(crate) struct Hits {
    targets: Vec<(Rect, Target)>,
    lists: Vec<(Rect, Focus)>,
    /// The folded columns, which draw out when the pointer comes over them.
    rails: Vec<(Rect, Focus)>,
    /// The row of the folded session header.
    folded: Option<Rect>,
    /// Where the pointer keeps the folded header out: as tall as it opens, and
    /// a little past its bottom.
    peek: Option<Rect>,
    /// How many rows the session header takes unfolded, when a frame drew it.
    pub(crate) header: Option<u16>,
    /// Where the pointer keeps the drawer out: as wide as it opens, and a
    /// little past its border, so a pointer that slips over the border stays.
    keep: Option<Rect>,
    /// The rail the drawer comes out of.
    drawer_rail: Option<Rect>,
    /// The screen's size.
    pub(crate) width: u16,
    pub(crate) height: u16,
    /// Where the terminal's cursor goes: after the text in the search box.
    pub(crate) cursor: Option<Position>,
    /// Where this frame scrolled each list to, for the next to start from.
    pub(crate) tops: Vec<(Focus, u16)>,
    /// The entry the session list's first line is in, when it lists entries.
    pub(crate) anchor: Option<Anchor>,
    /// Where the view stands among the entries held, when it lists entries.
    pub(crate) reach: Option<Reach>,
    /// The scrollbars of the lists that do not fit, with where each stands.
    pub(crate) bars: Vec<Track>,
    /// What this frame found at the place the session's thumb asked for.
    pub(crate) seek: Option<Seek>,
}

/// Whether a clipped draw region replaces earlier hit targets under it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HitLayer {
    Inline,
    Overlay,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum SessionPresence {
    Live,
    Stopped,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Completeness {
    Complete,
    Partial,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum TailLine {
    Present,
    Absent,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Filtering {
    Filtered,
    Unfiltered,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Hover {
    Hovered,
    Plain,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ScratchFiles {
    Show,
    Hide,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum HelpMode {
    Full,
    StandIn,
}

impl Hits {
    pub(crate) fn target(&self, column: u16, row: u16) -> Option<Target> {
        let at = Position::new(column, row);
        self.targets
            .iter()
            .find(|(area, _)| area.contains(at))
            .map(|(_, target)| *target)
    }

    /// What lies at `column`, `row`.
    pub(crate) fn under(&self, column: u16, row: u16) -> Under {
        let at = Position::new(column, row);
        let find = |areas: &[(Rect, Focus)]| {
            areas
                .iter()
                .find(|(area, _)| area.contains(at))
                .map(|(_, focus)| *focus)
        };
        Under {
            target: self.target(column, row),
            list: find(&self.lists),
            rail: find(&self.rails),
            keep: self.keep.is_some_and(|area| area.contains(at)),
            on_rail: self.drawer_rail.is_some_and(|area| area.contains(at)),
            fold: self.folded.is_some_and(|area| area.contains(at)),
            peek: self.peek.is_some_and(|area| area.contains(at)),
            size: (self.width, self.height),
        }
    }

    fn add(&mut self, area: Rect, target: Target) {
        self.targets.push((area, target));
    }

    /// Records what `draw` lays out for a part of the screen, and keeps only
    /// what lies in the rectangle `draw` returns. With [`HitLayer::Overlay`],
    /// what was recorded before and lies under that rectangle goes.
    fn within(&mut self, layer: HitLayer, draw: impl FnOnce(&mut Self) -> Rect) {
        let mut targets = mem::take(&mut self.targets);
        let mut lists = mem::take(&mut self.lists);
        let mut rails = mem::take(&mut self.rails);
        let mut bars = mem::take(&mut self.bars);
        let visible = draw(self);
        clip(&mut self.targets, visible);
        clip(&mut self.lists, visible);
        clip(&mut self.rails, visible);
        self.bars.retain(|track| track.area.intersects(visible));
        if layer == HitLayer::Overlay {
            targets.retain(|(area, _)| !area.intersects(visible));
        }
        self.targets.append(&mut targets);
        self.lists.append(&mut lists);
        self.rails.append(&mut rails);
        self.bars.append(&mut bars);
    }

    /// Forgets what lies under `area`, which something now covers.
    fn cover(&mut self, area: Rect) {
        self.targets.retain(|(under, _)| !under.intersects(area));
        self.lists.retain(|(under, _)| !under.intersects(area));
        self.rails.retain(|(under, _)| !under.intersects(area));
        self.bars.retain(|track| !track.area.intersects(area));
    }
}

/// `areas` cut to `visible`, less those that lie wholly outside it.
fn clip<T>(areas: &mut Vec<(Rect, T)>, visible: Rect) {
    areas.retain_mut(|(area, _)| {
        *area = area.intersection(visible);
        !area.is_empty()
    });
}

/// The session the session column shows, with its facts once read.
pub(crate) type Shown<'a> = Option<(&'a Agent, Option<&'a History>)>;

pub(crate) fn draw(frame: &mut Frame<'_>, app: &mut App, shown: Shown<'_>) -> Hits {
    // The layouts are the app's, and the drawing reads the rest of it.
    let mut layouts = mem::take(&mut app.layouts);
    let hits = draw_with(frame, app, &mut layouts, shown);
    app.layouts = layouts;
    app.note_header(hits.header);
    hits
}

fn draw_with(frame: &mut Frame<'_>, app: &App, layouts: &mut Layouts, shown: Shown<'_>) -> Hits {
    let mut hits = Hits {
        width: frame.area().width,
        height: frame.area().height,
        ..Hits::default()
    };
    let [body, search] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(3)]).areas(frame.area());
    // One column and one row in from the outermost ring, which never hovers.
    let body = pad(body, 1, 1);
    // A stand-in draws its pane's column across the whole body, with no
    // panes column to fold, in either arrangement.
    if app.is_stand_in() {
        view(frame, app, layouts, Focus::Session, body, shown, &mut hits);
    } else {
        match app.arrangement {
            Arrangement::Rails => rails(frame, app, layouts, body, shown, &mut hits),
            Arrangement::Single => single(frame, app, layouts, body, shown, &mut hits),
        }
    }
    if app.focus == Focus::Search {
        search_overlay(frame, app, body, &mut hits);
    }
    search_box(frame, app, search, &mut hits);
    if app.help {
        hits.targets.clear();
        hits.rails.clear();
        hits.folded = None;
        hits.peek = None;
        hits.bars.clear();
        hits.cursor = None;
        help(
            frame,
            if app.is_stand_in() {
                HelpMode::StandIn
            } else {
                HelpMode::Full
            },
        );
    }
    if let Some(cursor) = hits.cursor {
        frame.set_cursor_position(cursor);
    }
    hits
}

/// One column's content.
fn view(
    frame: &mut Frame<'_>,
    app: &App,
    layouts: &mut Layouts,
    column: Focus,
    area: Rect,
    shown: Shown<'_>,
    hits: &mut Hits,
) {
    match column {
        Focus::Panes | Focus::Search => panes_list(frame, app, area, hits),
        Focus::Sessions | Focus::Session => pane_view(frame, app, layouts, area, shown, hits),
    }
}

/// `area` less `x` columns on each side and `y` rows at the top.
fn pad(area: Rect, x: u16, y: u16) -> Rect {
    Rect {
        x: area.x + x,
        y: area.y + y,
        width: area.width.saturating_sub(2 * x),
        height: area.height.saturating_sub(y),
    }
}

/// Writes `line` into the one-row `area`.
fn put(frame: &mut Frame<'_>, area: Rect, line: Line<'_>) {
    frame.render_widget(Paragraph::new(line), area);
}

fn row_at(area: Rect, y: u16) -> Rect {
    Rect {
        y,
        height: 1,
        ..area
    }
}

/// `area` from `rows` rows down.
fn below(area: Rect, rows: u16) -> Rect {
    Rect {
        y: area.y + rows.min(area.height),
        height: area.height.saturating_sub(rows),
        ..area
    }
}

/// A rule across the one-row `area`.
fn rule(frame: &mut Frame<'_>, area: Rect, style: Style) {
    put(
        frame,
        area,
        Line::styled("─".repeat(usize::from(area.width)), style),
    );
}

/// What `draw` writes on a screen `width` columns by `height` rows, which
/// is blank where it writes nothing.
fn scratch(width: u16, height: u16, draw: impl FnOnce(&mut Frame<'_>)) -> Buffer {
    let Ok(mut terminal) = Terminal::new(TestBackend::new(width, height));
    let Ok(done) = terminal.draw(draw);
    done.buffer.clone()
}

/// Copies the cells of `area` from `from` into `buf`.
fn paste(buf: &mut Buffer, from: &Buffer, area: Rect) {
    for y in area.top()..area.bottom() {
        for x in area.left()..area.right() {
            if let (Some(cell), Some(slot)) = (from.cell((x, y)), buf.cell_mut((x, y))) {
                *slot = cell.clone();
            }
        }
    }
}

/// The whole number of rows that lies `t` of the way from `from` to `to`.
fn mix(from: u16, to: u16, t: f32) -> u16 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is rounded and floored at zero, and lies between two u16 values"
    )]
    let rows = (f32::from(from) + (f32::from(to) - f32::from(from)) * t)
        .round()
        .max(0.0) as u16;
    rows
}

/// Moves the cells of `area` `by` columns, right when positive, and blanks
/// the columns left behind.
fn shift(buf: &mut Buffer, area: Rect, by: i32) {
    if by == 0 {
        return;
    }
    let width = i32::from(area.width);
    for y in area.top()..area.bottom() {
        let row: Vec<Cell> = (area.left()..area.right())
            .map(|x| buf.cell((x, y)).cloned().unwrap_or(Cell::EMPTY))
            .collect();
        for (offset, x) in (area.left()..area.right()).enumerate() {
            let from = i32::try_from(offset).unwrap_or(0) - by;
            let cell = usize::try_from(from)
                .ok()
                .filter(|_| from < width)
                .and_then(|from| row.get(from).cloned())
                .unwrap_or(Cell::EMPTY);
            if let Some(slot) = buf.cell_mut((x, y)) {
                *slot = cell;
            }
        }
    }
}

fn centred(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    }
}

#[cfg(test)]
mod tests;
