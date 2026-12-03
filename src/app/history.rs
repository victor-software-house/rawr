//! The entries of each list that a window holds for a transcript.
//!
//! The daemon's facts carry the newest [`KEEP`] entries of each list. A window
//! asks for older ones in pages as the view nears the oldest it holds, and for
//! newer ones to reload what it dropped. The held entries are the facts' and
//! the pages' together, by entry ID, and at most [`HELD`] of each list. The
//! window drops the ones farthest from the view first, so the held entries may
//! have gaps, each recorded after the newest entry below it.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::mem;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::app::facts::{EntryId, Facts, KEEP, List, Said, Way};

/// The most entries a window holds of one list.
pub(crate) const HELD: usize = 3000;

/// How many entries a page asks for.
pub(crate) const PAGE: usize = 100;

/// How far back the lines the view moved count toward the lead.
const LEAD_WINDOW: Duration = Duration::from_millis(250);

/// The fewest lines the lead is.
const LEAD_MIN: usize = 200;

/// The most lines, and the most entries, each side of the view that are kept
/// from being dropped.
pub(crate) const NEAR: usize = 1000;

/// Whether more entries exist beyond a transcript page.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum PageTail {
    More,
    End,
}

/// The lines the view moved, either way, in the last [`LEAD_WINDOW`]: how far
/// ahead of the view a page must be asked for to land before the view reaches
/// its end.
#[derive(Debug, Default)]
pub(crate) struct Lead {
    moves: VecDeque<(Instant, usize)>,
    sum: usize,
}

impl Lead {
    /// The view was asked to scroll `lines` at `now`, up when below 0.
    pub(crate) fn scrolled(&mut self, lines: i64, now: Instant) {
        if lines != 0 {
            let moved = usize::try_from(lines.unsigned_abs()).unwrap_or(usize::MAX);
            self.moves.push_back((now, moved));
            self.sum = self.sum.saturating_add(moved);
        }
    }

    /// The lines to hold past the view's edges at `now`.
    pub(crate) fn lines(&mut self, now: Instant) -> usize {
        while let Some(&(at, moved)) = self.moves.front()
            && now.saturating_duration_since(at) > LEAD_WINDOW
        {
            self.moves.pop_front();
            self.sum -= moved;
        }
        self.sum.max(LEAD_MIN)
    }
}

/// Where a frame left the view in a list of entries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Reach {
    pub(crate) list: List,
    /// The newest and the oldest entry in view.
    pub(crate) first: EntryId,
    pub(crate) last: EntryId,
    /// The lines held past the view's bottom, and above its top, up to the
    /// edges of the run of held entries it is in.
    pub(crate) below: usize,
    pub(crate) above: usize,
    /// Whether a filter hides entries, so only the ones shown count.
    pub(crate) filtered: bool,
    /// The oldest and the newest entry held within the lead's lines of the
    /// view, which the window keeps when it drops entries.
    pub(crate) keep: (EntryId, EntryId),
}

/// A page the window asks the daemon for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ask {
    pub(crate) way: Way,
    pub(crate) list: List,
    /// The entry the page reads from: it holds the entries just before or just
    /// after this one.
    pub(crate) at: EntryId,
    pub(crate) count: usize,
}

/// For each gap in the held entries, the newest entry held below it and how
/// many entries are not held in it.
pub(crate) type Gaps = BTreeMap<EntryId, usize>;

/// What the view needs to know of the entries that are not held.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shape<'held> {
    pub(crate) gaps: &'held Gaps,
    /// How many entries older than the oldest held are not held.
    pub(crate) older: usize,
}

/// Keeps the held entries of the transcript `shown` alone: every other history
/// shrinks to the facts' newest entries, so the entries held stay bounded
/// across the sessions a window has shown.
pub(crate) fn keep_only(histories: &mut HashMap<PathBuf, History>, shown: &Path) {
    for (path, history) in histories {
        if path != shown {
            history.shrink();
        }
    }
}

/// A transcript's facts, with the entries of each list that the window holds.
#[derive(Debug, Default)]
pub(crate) struct History {
    /// The facts as the daemon sent them last, except that `log` and
    /// `activity` are the held entries.
    pub(crate) facts: Facts,
    lists: [Held; 2],
    /// The counts of the last read of the whole transcript, until a rewrite.
    counts: Option<Counts>,
}

/// What the tabs count: the conversation, the tool calls, and the files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Counts {
    pub(crate) log: usize,
    pub(crate) activity: usize,
    pub(crate) files: usize,
}

#[derive(Debug)]
struct Held {
    gaps: Gaps,
    /// Whether entries older than the oldest held exist.
    older: bool,
    /// The page asked for and not yet answered.
    flight: Option<Ask>,
    /// Where the last frame left the view.
    view: Option<Reach>,
    /// The entries in view when the last page failed, so the window asks again
    /// only once the view has moved to others.
    stalled: Option<(EntryId, EntryId)>,
    /// The entries the facts counted when they were last read whole.
    seen: Option<usize>,
    /// How many times what a page in flight reads from was lost: a rewrite of
    /// the transcript, or the daemon's connection. A jump asked for before
    /// one reads the old numbering.
    epoch: u64,
}

impl Default for Held {
    fn default() -> Self {
        Self {
            gaps: Gaps::new(),
            older: true,
            flight: None,
            view: None,
            stalled: None,
            seen: None,
            epoch: 0,
        }
    }
}

impl History {
    /// Takes the daemon's facts in. Returns the entries whose layout is stale.
    pub(crate) fn merge(&mut self, mut read: Facts) -> Vec<EntryId> {
        let mut stale = Vec::new();
        let epochs = List::BOTH.map(|list| self.lists[list.index()].epoch);
        for list in List::BOTH {
            let (older, total) = (read.older(list), read.whole.then(|| read.total(list)));
            let incoming = mem::take(read.entries_mut(list));
            let kept = mem::take(self.facts.entries_mut(list));
            *read.entries_mut(list) =
                self.lists[list.index()].take(kept, incoming, (older, total), &mut stale);
        }
        // A rewrite makes the counts of the last whole read stale.
        if List::BOTH
            .iter()
            .any(|list| self.lists[list.index()].epoch != epochs[list.index()])
        {
            self.counts = None;
        }
        if read.whole {
            self.counts = Some(Counts {
                log: read.log_total,
                activity: read.activity_total,
                files: read.touched(),
            });
        }
        self.facts = read;
        stale
    }

    /// What the tab labels count, and whether that is only the part read so
    /// far. While a read of the newest part follows a whole read, the labels
    /// keep the whole read's counts, or the new read's where it counts more.
    pub(crate) fn counts(&self) -> (Counts, bool) {
        match self.counts {
            Some(whole) if !self.facts.whole => (
                Counts {
                    log: whole.log.max(self.facts.log_total),
                    activity: whole.activity.max(self.facts.activity_total),
                    files: whole.files.max(self.facts.touched()),
                },
                false,
            ),
            Some(_) | None => (
                Counts {
                    log: self.facts.log_total,
                    activity: self.facts.activity_total,
                    files: self.facts.touched(),
                },
                !self.facts.whole,
            ),
        }
    }

    /// The answer to `ask` has come. An answer that is not to the page in
    /// flight, such as one asked for before a rewrite, is ignored. Returns the
    /// entries whose layout is stale: those it changed and those it dropped.
    pub(crate) fn land(&mut self, ask: Ask, entries: Vec<Said>, tail: PageTail) -> Vec<EntryId> {
        let held = &mut self.lists[ask.list.index()];
        if !held.asked(ask) {
            return Vec::new();
        }
        held.flight = None;
        held.land(self.facts.entries_mut(ask.list), ask, entries, tail)
    }

    /// A frame left the view at `reach`, with `lead` lines to hold past it.
    /// Returns the page to ask for, unless one is in flight already.
    pub(crate) fn settle(&mut self, reach: Reach, lead: usize) -> Option<Ask> {
        let held = &mut self.lists[reach.list.index()];
        held.view = Some(reach);
        if held.stalled == Some((reach.first, reach.last)) {
            return None;
        }
        held.stalled = None;
        if held.flight.is_some() {
            return None;
        }
        let mine = self.facts.entries(reach.list);
        // The gap below the run the view is in, and the run's oldest entry.
        let below = held.gaps.range(..reach.last).next_back().map(|(id, _)| *id);
        let oldest = below.map_or_else(
            || mine.first(),
            |newest| mine.get(mine.partition_point(|said| said.id <= newest)),
        )?;
        // A filter at the bound loads no more: a page that landed would only
        // push another out, and the entries older than the bound go unsearched.
        let room = !reach.filtered || mine.len() < HELD;
        let ask = if reach.below <= lead && room && (below.is_some() || held.older) {
            Ask {
                way: Way::Older,
                list: reach.list,
                at: oldest.id,
                count: PAGE,
            }
        } else if reach.above <= lead
            && let Some((newest, _)) = held.gaps.range(reach.first..).next()
        {
            Ask {
                way: Way::Newer,
                list: reach.list,
                at: *newest,
                count: PAGE,
            }
        } else {
            return None;
        };
        held.flight = Some(ask);
        Some(ask)
    }

    /// The page `ask` could not be read. The list stays open, and the page is
    /// asked for again when the view moves.
    pub(crate) fn fail(&mut self, ask: Ask) {
        let held = &mut self.lists[ask.list.index()];
        if held.asked(ask) {
            held.flight = None;
            held.stalled = held.view.map(|reach| (reach.first, reach.last));
        }
    }

    /// The window shows another transcript: cuts the held entries back to the
    /// newest [`KEEP`] of the facts, and forgets the pages, the gaps and the
    /// view. Coming back to this one loads pages again.
    fn shrink(&mut self) {
        for list in List::BOTH {
            let mine = self.facts.entries_mut(list);
            mine.drain(..mine.len().saturating_sub(KEEP));
            let epoch = self.lists[list.index()].epoch + 1;
            self.lists[list.index()] = Held {
                older: self.facts.older(list),
                epoch,
                ..Held::default()
            };
        }
    }

    /// The daemon connection was lost, and with it the pages in flight.
    pub(crate) fn lost(&mut self) {
        for held in &mut self.lists {
            held.flight = None;
            held.epoch += 1;
        }
    }

    /// Which generation of `list` the numbering of its entries is in, which
    /// changes when a rewrite or a lost connection ends a page's meaning.
    pub(crate) fn epoch(&self, list: List) -> u64 {
        self.lists[list.index()].epoch
    }

    /// The page of the entries around a place has come: `entries`, oldest
    /// first, with whether the transcript has more before them. They
    /// join the held ones, with a gap on each side where the held ones do not
    /// reach them. Returns the entries whose layout is stale, and how many of
    /// the page's entries were not held before.
    pub(crate) fn land_around(
        &mut self,
        list: List,
        entries: Vec<Said>,
        older: PageTail,
    ) -> (Vec<EntryId>, usize) {
        let total = self.facts.total(list);
        self.lists[list.index()].land_around(
            self.facts.entries_mut(list),
            (list, total),
            entries,
            older,
        )
    }

    /// Whether `list` has older entries than the held ones, which a filter does
    /// not search because the window holds as many as it may.
    pub(crate) fn unsearched(&self, list: List) -> bool {
        self.lists[list.index()].older && self.facts.entries(list).len() >= HELD
    }

    /// What the view needs to know of the entries of `list` not held.
    pub(crate) fn shape(&self, list: List) -> Shape<'_> {
        let held = &self.lists[list.index()];
        let missing: usize = held.gaps.values().sum();
        let have = self.facts.entries(list).len();
        // The daemon says older entries exist, so the count of them is not 0
        // however the held ones and the gaps add up.
        let older = if held.older {
            self.facts.total(list).saturating_sub(have + missing).max(1)
        } else {
            0
        };
        Shape {
            gaps: &held.gaps,
            older,
        }
    }
}

impl Held {
    /// Whether `ask` is the page in flight: the same way, from the same entry.
    fn asked(&self, ask: Ask) -> bool {
        self.flight
            .is_some_and(|flight| (flight.way, flight.at) == (ask.way, ask.at))
    }

    /// Joins the facts' `incoming` entries to the `kept` ones, which are the
    /// facts' earlier and the pages'. `older` is whether the facts say entries
    /// older than theirs exist, and `total` how many entries they count when
    /// they are read whole.
    fn take(
        &mut self,
        kept: Vec<Said>,
        incoming: Vec<Said>,
        (older, total): (bool, Option<usize>),
        stale: &mut Vec<EntryId>,
    ) -> Vec<Said> {
        let before = mem::replace(&mut self.seen, total);
        if kept.is_empty() {
            self.gaps.clear();
            self.older = older;
            return incoming;
        }
        if !older {
            self.older = false;
        }
        let (Some(newest_held), Some(newest_new)) = (
            kept.last().map(|said| said.id),
            incoming.last().map(|said| said.id),
        ) else {
            return kept;
        };
        // A transcript written again numbers its entries again.
        if newest_new < newest_held {
            stale.extend(kept.iter().map(|said| said.id));
            self.gaps.clear();
            self.older = older;
            // A page in flight reads the old numbering.
            self.flight = None;
            self.epoch += 1;
            self.view = None;
            self.stalled = None;
            return incoming;
        }
        let oldest_new = incoming.first().map(|said| said.id);
        let incoming_len = incoming.len();
        let mut all: BTreeMap<EntryId, Said> =
            kept.into_iter().map(|said| (said.id, said)).collect();
        let mut shared = false;
        for said in incoming {
            if let Some(held) = all.get(&said.id) {
                shared = true;
                if *held != said {
                    stale.push(said.id);
                }
            }
            all.insert(said.id, said);
        }
        // Facts that share no entry with the held ones may leave entries
        // between them, which a page will tell.
        if !shared && oldest_new.is_some_and(|oldest| oldest > newest_held) {
            // Two readings of the whole transcript tell how many are between.
            let between = before
                .zip(total)
                .map_or(0, |(before, total)| total.saturating_sub(before));
            self.gaps
                .insert(newest_held, between.saturating_sub(incoming_len));
        }
        let mut merged: Vec<Said> = all.into_values().collect();
        self.trim(&mut merged, Way::Newer, None, stale);
        merged
    }

    /// Joins the page `entries`, the answer to `ask`, to `mine`.
    fn land(
        &mut self,
        mine: &mut Vec<Said>,
        ask: Ask,
        entries: Vec<Said>,
        tail: PageTail,
    ) -> Vec<EntryId> {
        let more = tail == PageTail::More;
        let mut stale = Vec::new();
        let (first, last) = (
            entries.first().map(|said| said.id),
            entries.last().map(|said| said.id),
        );
        let mut added = Vec::new();
        for said in entries {
            match mine.binary_search_by_key(&said.id, |held| held.id) {
                // The facts' entry is the live one, unless it lacks a result.
                Ok(at) => {
                    if mine[at].result.is_none() && said.result.is_some() {
                        stale.push(said.id);
                        mine[at] = said;
                    }
                }
                Err(_) => added.push(said),
            }
        }
        let fresh = added.len();
        match ask.way {
            Way::Older => {
                let below = self.gaps.range(..ask.at).next_back().map(|(id, _)| *id);
                if let Some(newest) = below {
                    if !more || first.is_none_or(|first| first <= newest) {
                        self.gaps.remove(&newest);
                    } else if let Some(missing) = self.gaps.get_mut(&newest) {
                        *missing = missing.saturating_sub(fresh);
                    }
                }
                if !more {
                    self.older = false;
                }
            }
            Way::Newer => {
                let next = mine
                    .get(mine.partition_point(|said| said.id <= ask.at))
                    .map(|said| said.id);
                if let Some(missing) = self.gaps.remove(&ask.at)
                    && more
                    && let (Some(last), Some(next)) = (last, next)
                    && last < next
                {
                    self.gaps.insert(last, missing.saturating_sub(fresh));
                }
            }
        }
        mine.extend(added);
        mine.sort_by_key(|said| said.id);
        self.trim(mine, ask.way, first.zip(last), &mut stale);
        stale
    }

    /// Joins the page `entries` of the entries around a place to `mine`, of
    /// which `total` entries are counted in all. Returns the entries whose
    /// layout is stale, and how many of the page's were not held before.
    ///
    /// Held entries are in runs with a gap between two, recorded with how many
    /// entries it misses. The page is a run of its own, or joins the ones it
    /// reaches. Where it lies in a gap, or in the older entries, the entries
    /// that were missing there and are not in the page are shared between the
    /// two sides of it by how many bytes of the transcript each side has,
    /// since the daemon does not count them.
    fn land_around(
        &mut self,
        mine: &mut Vec<Said>,
        (kind, total): (List, usize),
        entries: Vec<Said>,
        older: PageTail,
    ) -> (Vec<EntryId>, usize) {
        let older_more = older == PageTail::More;
        let mut stale = Vec::new();
        let (Some(first), Some(last)) = (
            entries.first().map(|said| said.id),
            entries.last().map(|said| said.id),
        ) else {
            return (stale, 0);
        };
        // The newest held entry older than the page, and the oldest newer.
        let below = mine.partition_point(|said| said.id < first);
        let end = mine.partition_point(|said| said.id <= last);
        let older_held = below.checked_sub(1).map(|at| mine[at].id);
        let newer_held = mine.get(end).map(|said| said.id);
        let mut fresh = Vec::new();
        for said in entries {
            match mine.binary_search_by_key(&said.id, |held| held.id) {
                Ok(at) => {
                    if mine[at].result.is_none() && said.result.is_some() {
                        stale.push(said.id);
                        mine[at] = said;
                    }
                }
                Err(_) => fresh.push(said),
            }
        }
        let fresh_in = |from: Option<EntryId>, to: Option<EntryId>| {
            fresh
                .iter()
                .filter(|said| {
                    from.is_none_or(|from| said.id > from) && to.is_none_or(|to| said.id < to)
                })
                .count()
        };
        let first_held = below < end && mine[below].id == first;
        let last_held = below < end && mine[end - 1].id == last;
        if below == end {
            // No held entry is in the page: it lies in one gap.
            let missing = match older_held {
                Some(newest) => self.gaps.get(&newest).copied().unwrap_or(0),
                None if self.older => {
                    total.saturating_sub(mine.len() + self.gaps.values().sum::<usize>())
                }
                None => 0,
            };
            let left = missing.saturating_sub(fresh.len());
            let before = if older_held.is_some() || older_more {
                first
                    .line
                    .saturating_sub(older_held.map_or(0, |held| held.line))
            } else {
                0
            };
            let after = newer_held.map_or(0, |held| held.line.saturating_sub(last.line));
            let (down, up) = share(left, before, after);
            if let Some(newest) = older_held {
                self.gaps.insert(newest, down);
            }
            if newer_held.is_some() {
                self.gaps.insert(last, up);
            }
        } else {
            // The page reaches held entries, which close the gaps it spans.
            if !first_held && let Some(newest) = older_held {
                let missing = self.gaps.get(&newest).copied().unwrap_or(0);
                let filled = fresh_in(None, Some(mine[below].id));
                self.gaps.insert(newest, missing.saturating_sub(filled));
            }
            for held in &mine[below..end - 1] {
                self.gaps.remove(&held.id);
            }
            let newest_inside = mine[end - 1].id;
            if !last_held && let Some(missing) = self.gaps.remove(&newest_inside) {
                let filled = fresh_in(Some(newest_inside), None);
                self.gaps.insert(last, missing.saturating_sub(filled));
            }
        }
        if older_held.is_none() && !first_held {
            self.older = older_more;
        }
        let added = fresh.len();
        mine.extend(fresh);
        mine.sort_by_key(|said| said.id);
        // The view is where the page is, so the entries dropped to stay within
        // [`HELD`] are the ones farthest from it.
        self.view = Some(Reach {
            list: kind,
            first: last,
            last: first,
            below: 0,
            above: 0,
            filtered: false,
            keep: (first, last),
        });
        self.stalled = None;
        self.trim(mine, Way::Older, Some((first, last)), &mut stale);
        (stale, added)
    }

    /// Drops entries from `mine` while it holds more than [`HELD`], the ones
    /// farthest from the view first, and on the side the view leaves, which is
    /// the one opposite the page that `landed`. The view and the lead past it
    /// stay, and so do the newest [`KEEP`] and the `page` that just landed,
    /// from its first entry to its last.
    fn trim(
        &mut self,
        mine: &mut Vec<Said>,
        landed: Way,
        page: Option<(EntryId, EntryId)>,
        stale: &mut Vec<EntryId>,
    ) {
        let len = mine.len();
        let excess = len.saturating_sub(HELD);
        if excess == 0 {
            return;
        }
        let index = |id: EntryId| mine.partition_point(|said| said.id < id);
        // The entries to keep around the view: the lead's lines, as the view
        // counted them, and at most [`NEAR`] entries past it. Without a view,
        // the end the page landed at.
        let (keep_lo, keep_hi) = self.view.map_or_else(
            || {
                let at = match landed {
                    Way::Older => 0,
                    Way::Newer => len - 1,
                };
                (
                    at.saturating_sub(LEAD_MIN),
                    at.saturating_add(LEAD_MIN).min(len - 1),
                )
            },
            |reach| {
                (
                    index(reach.keep.0).max(index(reach.last).saturating_sub(NEAR)),
                    index(reach.keep.1)
                        .min(index(reach.first).saturating_add(NEAR))
                        .min(len - 1),
                )
            },
        );
        let pinned = len.saturating_sub(KEEP);
        let older_side = 0..keep_lo.min(pinned);
        let newer_side = (keep_hi + 1).min(pinned)..pinned;
        let order: Vec<usize> = match landed {
            Way::Older => newer_side.rev().chain(older_side).collect(),
            Way::Newer => older_side.chain(newer_side.rev()).collect(),
        };
        // The page that just landed, and the entry a page in flight reads from.
        let page = page.map(|(first, last)| index(first)..=index(last));
        let reading = self.flight.map(|ask| index(ask.at));
        let mut gone = vec![false; len];
        for at in order
            .into_iter()
            .filter(|at| !page.as_ref().is_some_and(|page| page.contains(at)))
            .filter(|at| reading != Some(*at))
            .take(excess)
        {
            gone[at] = true;
        }
        // The entries left, and a gap after the newest of those below each run
        // dropped, which takes in the gaps inside the run.
        let mut kept: Vec<Said> = Vec::with_capacity(len);
        let mut dropped = 0;
        for (at, said) in mem::take(mine).into_iter().enumerate() {
            if gone[at] {
                dropped += 1 + self.gaps.remove(&said.id).unwrap_or(0);
                stale.push(said.id);
                continue;
            }
            if dropped > 0 {
                match kept.last() {
                    Some(below) => *self.gaps.entry(below.id).or_default() += dropped,
                    None => self.older = true,
                }
                dropped = 0;
            }
            kept.push(said);
        }
        *mine = kept;
    }
}

/// `entries` shared between a side with `before` bytes and one with `after`:
/// the first side's share, and the second's. Both sides empty gives it all to
/// the second.
fn share(entries: usize, before: u64, after: u64) -> (usize, usize) {
    let down = if before == 0 {
        0
    } else if after == 0 {
        entries
    } else {
        let part = u128::try_from(entries).unwrap_or(0) * u128::from(before)
            / (u128::from(before) + u128::from(after));
        usize::try_from(part).unwrap_or(entries)
    };
    (down, entries - down)
}

#[cfg(test)]
mod tests;
