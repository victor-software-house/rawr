//! Prompts and activity entry placement, anchored scrolling, and seek mapping.

use std::collections::HashSet;
use std::ops::Range;

use ratatui::text::Line;
use rawr_core::facts::{EntryId, List, Said};

use super::entry_layout::{entry_row, lay_out};
use super::format::Rows;
use super::{Filtering, Hover, TailLine};
use crate::history::{Gaps, NEAR, Reach, Shape};
use crate::layouts::{Folding, Layouts};
use crate::state::{self, Anchor, App, Focus, Seek, Target};
use crate::theme;

/// The width of the age column and the fold marker before every entry.
pub(super) const AGE: usize = 10;

/// The line of a tab of entries that ends a filtered list the window stopped
/// loading.
pub(super) const UNSEARCHED: &str =
    "Older entries are not searched; ctrl+f searches the whole session.";

/// What a tab of entries shows: the rows in view, with where the view stands.
pub(super) struct Entries {
    /// The rows in view, from the first line on screen.
    pub(super) lines: Vec<Line<'static>>,
    /// Which line of the list each row that takes a click is.
    pub(super) rows: Rows,
    /// How many lines the held entries have.
    pub(super) total: usize,
    /// The first line on screen.
    pub(super) top: u16,
    /// The entry that line belongs to, unless it is the first line.
    pub(super) anchor: Option<Anchor>,
    /// Where the view stands among the held entries, when it shows any.
    pub(super) reach: Option<Reach>,
    /// The scrollbar's position and length, which count the entries not held.
    pub(super) bar: (usize, usize),
    /// What was found at the place the scrollbar's thumb asked for, if it did.
    pub(super) seek: Option<Seek>,
}

/// The entries a tab lists, and what is known of those not held.
pub(super) struct Source<'a> {
    pub(super) list: List,
    pub(super) entries: &'a [Said],
    pub(super) shape: Shape<'a>,
    /// Whether the list stopped loading older entries under a filter.
    pub(super) unsearched: bool,
}

/// An entry of a list, placed by the lines before it.
pub(super) struct Placed {
    /// Its place among the items.
    pub(super) index: usize,
    pub(super) id: EntryId,
    pub(super) open: bool,
    /// The run of held entries it is in, counted from the newest; the entries
    /// not held in a gap separate two runs.
    pub(super) run: usize,
    /// The line of the list its first row is.
    pub(super) start: usize,
    pub(super) height: usize,
}

/// Where the view stands among the lines of the held entries.
struct Stand {
    /// The first line on screen.
    top: usize,
    /// The lines of the run of held entries the view is in.
    lo: usize,
    hi: usize,
    /// Whether the run ends with the line that says older entries are not
    /// searched, which `hi` counts.
    tail: bool,
}

/// Where the view of `height` lines stands among the `placed` entries: at the
/// line the scrollbar's thumb asks for, `seek`, as a run and a line of the held
/// entries, else at the scroll's anchor entry, or at its line when it has none,
/// and never out of the run of held entries that entry is in. `tail` is whether
/// the oldest run ends with one more line.
fn stand(
    app: &App,
    placed: &[Placed],
    height: u16,
    tail: TailLine,
    seek: Option<(usize, usize)>,
) -> Stand {
    let scroll = app.scroll_of(Focus::Session);
    let anchored = seek
        .map(|(run, line)| (run, 0, i64::try_from(line).unwrap_or(i64::MAX)))
        .or_else(|| {
            scroll.anchor.and_then(|anchor| {
                // The entry itself, else the nearest newer one still listed.
                let (entry, line) = match placed.iter().find(|entry| entry.id == anchor.id) {
                    Some(entry) => (entry, anchor.line),
                    None => (placed.iter().rfind(|entry| entry.id > anchor.id)?, 0),
                };
                // The wheel's steps since the last frame count wherever the
                // view stands.
                let line = i64::from(line).saturating_add(i64::from(anchor.moved));
                Some((entry.run, entry.start, line))
            })
        });
    let current = anchored
        .map(|(run, ..)| run)
        .or_else(|| placed.first().map(|entry| entry.run))
        .unwrap_or(0);
    let wanted = anchored.map_or_else(
        || i64::from(scroll.top),
        |(_, start, line)| {
            i64::try_from(start)
                .unwrap_or(i64::MAX)
                .saturating_add(line)
        },
    );
    let mut in_run = placed.iter().filter(|entry| entry.run == current);
    let first = in_run.next();
    let lo = first.map_or(0, |entry| entry.start);
    let end = in_run
        .next_back()
        .or(first)
        .map_or(lo, |entry| entry.start + entry.height);
    let tail = tail == TailLine::Present && placed.last().is_some_and(|last| last.run == current);
    let hi = end.max(lo) + usize::from(tail);
    let top = usize::try_from(wanted.max(0))
        .unwrap_or(0)
        .clamp(lo, hi.saturating_sub(usize::from(height)).max(lo));
    Stand { top, lo, hi, tail }
}

/// Renders the visible rows of `shown` entries in `visible`.
fn visible_entry_rows(
    app: &App,
    layouts: &mut Layouts,
    items: &[Said],
    shown: &[&Placed],
    width: usize,
    visible: Range<usize>,
) -> (Vec<Line<'static>>, Rows) {
    let mut lines = Vec::new();
    let mut rows = Rows::new();
    for entry in shown {
        let item = &items[entry.index];
        let folding = if entry.open {
            Folding::Open
        } else {
            Folding::Folded
        };
        let laid = layouts.get(entry.id, folding, || lay_out(item, folding, width));
        let hover = if app.hover == Some(Target::Entry(entry.id)) {
            Hover::Hovered
        } else {
            Hover::Plain
        };
        let from = visible.start.saturating_sub(entry.start);
        let to = (visible.end - entry.start).min(entry.height);
        for row in from..to {
            lines.push(entry_row(item, laid, row, folding, hover));
            if laid.folds {
                rows.push((entry.start + row, None, Target::Entry(entry.id)));
            }
        }
    }
    (lines, rows)
}

/// The entries of the prompts or the activity, newest first, as Claude
/// Code draws them. A folded entry shows its first lines with how many it
/// leaves out; a click opens it.
///
/// Each entry is laid out once for the width and its fold state. The rows of
/// the entries in the view of `height` lines are built from that, and the view
/// stands where the scroll's anchor entry now lies. It never leaves the run of
/// held entries that entry is in, so it never draws a line it does not hold.
pub(super) fn said(
    app: &App,
    layouts: &mut Layouts,
    open: Option<&HashSet<EntryId>>,
    Source {
        list,
        entries: items,
        shape,
        unsearched,
    }: Source<'_>,
    width: usize,
    height: u16,
) -> Entries {
    let filter = app.filter(Focus::Session);
    let (placed, total) = place(app, layouts, open, (items, shape.gaps), width);
    let filtered = !filter.is_empty();
    let filtering = if filtered {
        Filtering::Filtered
    } else {
        Filtering::Unfiltered
    };
    let tail_line = if unsearched {
        TailLine::Present
    } else {
        TailLine::Absent
    };
    let asked = app.scroll_of(Focus::Session).seek;
    let seek = asked.and_then(|at| seek_line(&placed, shape, filtering, (at, total)));
    let Stand { top, lo, hi, tail } = stand(app, &placed, height, tail_line, seek);
    let anchor = if top == 0 {
        None
    } else {
        placed
            .iter()
            .rfind(|entry| entry.height > 0 && entry.start <= top)
            .map(|entry| Anchor {
                id: entry.id,
                line: i32::try_from(top - entry.start).unwrap_or(i32::MAX),
                moved: 0,
            })
    };
    let bottom = (top + usize::from(height)).min(hi);
    let shown: Vec<&Placed> = placed
        .iter()
        .filter(|entry| entry.start < bottom && entry.start + entry.height > top)
        .collect();
    let (mut lines, rows) = visible_entry_rows(app, layouts, items, &shown, width, top..bottom);
    if tail && bottom == hi {
        lines.push(Line::styled(UNSEARCHED, theme::dim()));
    }
    let lead = app.ahead.min(NEAR);
    let reach = shown
        .first()
        .zip(shown.last())
        .map(|(newest, oldest)| Reach {
            list,
            first: newest.id,
            last: oldest.id,
            below: hi.saturating_sub(top + usize::from(height)),
            above: top - lo,
            filtered,
            keep: within(&placed, (newest.id, oldest.id), lead),
        })
        // With no entry shown, the view stands at the oldest held entry, so a
        // filter that shows nothing still loads pages.
        .or_else(|| {
            let oldest = items.first()?.id;
            filtered.then_some(Reach {
                list,
                first: oldest,
                last: oldest,
                below: 0,
                above: 0,
                filtered,
                keep: (oldest, oldest),
            })
        });
    // A filter shows held entries only, so it counts none that are not held.
    let counted = if filtered { None } else { reach };
    let bar = bar(
        shape,
        counted,
        (top, total + usize::from(tail), placed.len()),
    );
    // A filter counts no entry that is not held, so no place lies past them.
    let seek = asked.and_then(|at| match seek {
        Some(_) => Some(Seek::Held),
        None if filtered => None,
        None => seek_byte(&placed, shape, (at, total)).map(|byte| Seek::Past(list, byte)),
    });
    Entries {
        lines,
        rows,
        total,
        top: u16::try_from(top).unwrap_or(u16::MAX),
        anchor,
        reach,
        bar,
        seek,
    }
}

/// The oldest and the newest of the `placed` entries that lie within `lead`
/// lines of the entries in view, `newest` to `oldest`, the entries in view too.
pub(super) fn within(
    placed: &[Placed],
    (newest, oldest): (EntryId, EntryId),
    lead: usize,
) -> (EntryId, EntryId) {
    let at = |id: EntryId| placed.iter().position(|entry| entry.id == id).unwrap_or(0);
    // The entry that lies `lead` lines out along `entries`, else the last.
    let farthest = |entries: &mut dyn Iterator<Item = &Placed>, from: EntryId| {
        let mut lines = 0;
        let mut id = from;
        for entry in entries {
            if lines >= lead {
                break;
            }
            lines += entry.height;
            id = entry.id;
        }
        id
    };
    (
        farthest(&mut placed.iter().skip(at(oldest) + 1), oldest),
        farthest(&mut placed.iter().take(at(newest)).rev(), newest),
    )
}

/// The `items` that pass the filter, newest first, placed by the lines before
/// them, with how many lines they take. A gap is recorded after the newest
/// entry below it.
fn place(
    app: &App,
    layouts: &mut Layouts,
    open: Option<&HashSet<EntryId>>,
    (items, gaps): (&[Said], &Gaps),
    width: usize,
) -> (Vec<Placed>, usize) {
    let filter = app.filter(Focus::Session);
    let mut placed: Vec<Placed> = Vec::with_capacity(items.len());
    let mut total = 0;
    let mut run = 0;
    for (index, item) in items.iter().enumerate().rev() {
        if gaps.contains_key(&item.id) {
            run += 1;
        }
        if !filter.is_empty() && !state::passes(filter, &item.searched()) {
            continue;
        }
        let open = open.is_some_and(|open| open.contains(&item.id));
        let folding = if open { Folding::Open } else { Folding::Folded };
        let height = layouts
            .get(item.id, folding, || lay_out(item, folding, width))
            .lines
            .len();
        placed.push(Placed {
            index,
            id: item.id,
            open,
            run,
            start: total,
            height,
        });
        total += height;
    }
    (placed, total)
}

/// The run of held entries and the line of the `placed` ones that the
/// scrollbar's line `at` stands for, among `total` lines held: the inverse of
/// [`bar`]. `None` when no held entry covers it, because it falls in a gap or
/// among the older entries not held. A filter counts none that are not held.
pub(super) fn seek_line(
    placed: &[Placed],
    shape: Shape<'_>,
    filtering: Filtering,
    (at, total): (usize, usize),
) -> Option<(usize, usize)> {
    placed.chunk_by(|a, b| a.run == b.run).find_map(|run| {
        let (first, last) = (run.first()?, run.last()?);
        let lines = last.start + last.height - first.start;
        // The gaps above the run's newest entry move it down the bar.
        let above: usize = match filtering {
            Filtering::Filtered => 0,
            Filtering::Unfiltered => shape
                .gaps
                .range(first.id..)
                .map(|(_, missing)| *missing)
                .sum(),
        };
        let from = first.start + tall(above, total, placed.len());
        (from..from + lines)
            .contains(&at)
            .then(|| (first.run, first.start + (at - from)))
    })
}

/// The byte of the transcript that the scrollbar's line `at`, which no held
/// entry covers, stands for: inside the gap it falls in, or among the entries
/// older than the held ones, by how far into it the line is. The list shows the
/// newest entries first, so the top of a gap is the byte of the oldest entry
/// held above it, its bottom the byte of the newest held below it, and the
/// older entries end at the transcript's first byte. `None` when no entry is
/// held.
pub(super) fn seek_byte(
    placed: &[Placed],
    shape: Shape<'_>,
    (at, total): (usize, usize),
) -> Option<u64> {
    // Where the runs of held entries seen so far end on the bar, and the byte
    // of the oldest entry among them.
    let mut above: Option<(usize, u64)> = None;
    for run in placed.chunk_by(|a, b| a.run == b.run) {
        let (first, last) = (run.first()?, run.last()?);
        let gaps: usize = shape
            .gaps
            .range(first.id..)
            .map(|(_, missing)| *missing)
            .sum();
        let from = first.start + tall(gaps, total, placed.len());
        if let Some((end, newer)) = above
            && at < from
        {
            return Some(between(
                (at.saturating_sub(end), from - end),
                (newer, first.id.line),
            ));
        }
        above = Some((from + last.start + last.height - first.start, last.id.line));
    }
    let (end, oldest) = above?;
    let older = tall(shape.older, total, placed.len());
    Some(between((at.saturating_sub(end), older), (oldest, 0)))
}

/// The byte `far` of `span` of the way from `top` down to `bottom`, the two
/// bytes of the transcript that end a stretch of the bar.
fn between((far, span): (usize, usize), (top, bottom): (u64, u64)) -> u64 {
    let far = u128::try_from(far.min(span)).unwrap_or(0);
    let span = u128::try_from(span.max(1)).unwrap_or(1);
    let down = u128::from(top.saturating_sub(bottom)) * far / span;
    top.saturating_sub(u64::try_from(down).unwrap_or(u64::MAX))
}

/// How many lines `entries` entries not held take: as many as those held take
/// on average, `held` entries taking `total` lines.
fn tall(entries: usize, total: usize, held: usize) -> usize {
    entries * total / held.max(1)
}

/// The scrollbar's position and length for a view of the held entries that
/// starts at line `top` of `total` lines, which `held` entries take. The
/// entries not held count as tall as those held are on average. `reach` is
/// `None` for a view that counts none.
fn bar(
    shape: Shape<'_>,
    reach: Option<Reach>,
    (top, total, held): (usize, usize, usize),
) -> (usize, usize) {
    let Some(reach) = reach else {
        return (top, total);
    };
    let not_held = shape.gaps.values().sum::<usize>() + shape.older;
    // The gaps above the view's first entry move the thumb down.
    let above: usize = shape
        .gaps
        .range(reach.first..)
        .map(|(_, missing)| *missing)
        .sum();
    (
        top + tall(above, total, held),
        total + tall(not_held, total, held),
    )
}
