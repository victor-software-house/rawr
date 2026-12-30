//! The entries of each list that a window holds for a transcript.
//!
//! The daemon's facts carry the newest [`KEEP`] entries of each list. A window
//! asks for older ones in pages as the view nears the oldest it holds, and for
//! newer ones to reload what it dropped. The held entries are the facts' and
//! the pages' together, by entry ID, and at most [`HELD`] of each list. The
//! window drops the ones farthest from the view first, so the held entries may
//! have gaps, each recorded after the newest entry below it.

mod held;

use std::{
    collections::{BTreeMap, VecDeque},
    mem,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use held::Held;
use rawr_core::facts::{EntryId, Facts, KEEP, List, Said, Way};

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

    /// The lines to hold past the view's borders at `now`.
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
    /// borders of the run of held entries it is in.
    pub(crate) below: usize,
    pub(crate) above: usize,
    /// Whether a filter hides entries, so only the ones shown count.
    pub(crate) filtered: bool,
    /// The oldest and the newest entry held within the lead's lines of the
    /// view, which the window keeps when it drops entries.
    pub(crate) keep: (EntryId, EntryId),
}

/// A page of [`PAGE`] entries the window asks the daemon for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ask {
    pub(crate) way: Way,
    pub(crate) list: List,
    /// The entry the page reads from: it holds the entries just before or just
    /// after this one.
    pub(crate) at: EntryId,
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
pub(crate) fn keep_only(histories: &mut BTreeMap<PathBuf, History>, shown: &Path) {
    for (path, history) in histories {
        if path != shown {
            history.shrink();
        }
    }
}

/// One value per transcript list (`Log`, `Activity`).
#[derive(Debug, Default)]
struct ByList<T> {
    log: T,
    activity: T,
}

impl<T> ByList<T> {
    const fn get(&self, list: List) -> &T {
        match list {
            List::Log => &self.log,
            List::Activity => &self.activity,
        }
    }

    fn get_mut(&mut self, list: List) -> &mut T {
        match list {
            List::Log => &mut self.log,
            List::Activity => &mut self.activity,
        }
    }

    fn map<U>(&self, mut f: impl FnMut(&T) -> U) -> ByList<U> {
        ByList {
            log: f(&self.log),
            activity: f(&self.activity),
        }
    }

    fn as_muts(&mut self) -> [&mut T; 2] {
        [&mut self.log, &mut self.activity]
    }
}

/// A transcript's facts, with the entries of each list that the window holds.
#[derive(Debug, Default)]
pub(crate) struct History {
    /// The facts as the daemon sent them last, except that `log` and
    /// `activity` are the held entries.
    pub(crate) facts: Facts,
    lists: ByList<Held>,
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

impl Counts {
    fn from_facts(facts: &Facts) -> Self {
        Self {
            log: facts.log_total,
            activity: facts.activity_total,
            files: facts.touched(),
        }
    }
}

impl History {
    /// Takes the daemon's facts in. Returns the entries whose layout is stale.
    pub(crate) fn merge(&mut self, mut read: Facts) -> Vec<EntryId> {
        let mut stale = Vec::new();
        let epochs = self.lists.map(|held| held.epoch);
        for list in List::BOTH {
            let (older, total) = (read.older(list), read.whole.then(|| read.total(list)));
            let incoming = mem::take(read.entries_mut(list));
            let kept = mem::take(self.facts.entries_mut(list));
            *read.entries_mut(list) =
                self.lists
                    .get_mut(list)
                    .take(kept, incoming, (older, total), &mut stale);
        }
        // A rewrite makes the counts of the last whole read stale.
        if List::BOTH
            .iter()
            .any(|list| self.lists.get(*list).epoch != *epochs.get(*list))
        {
            self.counts = None;
        }
        if read.whole {
            self.counts = Some(Counts::from_facts(&read));
        }
        self.facts = read;
        stale
    }

    /// What the tab labels count, and whether that is only the part read so
    /// far. While a read of the newest part follows a whole read, the labels
    /// keep the whole read's counts, or the new read's where it counts more.
    pub(crate) fn counts(&self) -> (Counts, bool) {
        let current = Counts::from_facts(&self.facts);
        match self.counts {
            Some(whole) if !self.facts.whole => (
                Counts {
                    log: whole.log.max(current.log),
                    activity: whole.activity.max(current.activity),
                    files: whole.files.max(current.files),
                },
                false,
            ),
            Some(_) | None => (current, !self.facts.whole),
        }
    }

    /// The answer to `ask` has come. An answer that is not to the page in
    /// flight, such as one asked for before a rewrite, is ignored. Returns the
    /// entries whose layout is stale: those it changed and those it dropped.
    pub(crate) fn land(&mut self, ask: Ask, entries: Vec<Said>, tail: PageTail) -> Vec<EntryId> {
        let held = self.lists.get_mut(ask.list);
        if !held.asked(ask) {
            return Vec::new();
        }
        held.flight = None;
        held.land(self.facts.entries_mut(ask.list), ask, entries, tail)
    }

    /// A frame left the view at `reach`, with `lead` lines to hold past it.
    /// Returns the page to ask for, unless one is in flight already.
    pub(crate) fn settle(&mut self, reach: Reach, lead: usize) -> Option<Ask> {
        let held = self.lists.get_mut(reach.list);
        held.view = Some(reach);
        if held.stalled == Some((reach.first, reach.last)) {
            return None;
        }
        held.stalled = None;
        if held.flight.is_some() {
            None
        } else {
            let mine = self.facts.entries(reach.list);
            // The gap below the run the view is in, and the run's oldest
            // entry.
            let below = held.gaps.range(..reach.last).next_back().map(|(id, _)| *id);
            let oldest = below.map_or_else(
                || mine.first(),
                |newest| mine.get(mine.partition_point(|said| said.id <= newest)),
            )?;
            // A filter at the bound loads no more: a page that landed would
            // only push another out, and the entries older than the bound
            // go unsearched.
            let room = !reach.filtered || mine.len() < HELD;
            let ask = if reach.below <= lead && room && (below.is_some() || held.older) {
                Some(Ask {
                    way: Way::Older,
                    list: reach.list,
                    at: oldest.id,
                })
            } else if reach.above <= lead
                && let Some((newest, _)) = held.gaps.range(reach.first..).next()
            {
                Some(Ask {
                    way: Way::Newer,
                    list: reach.list,
                    at: *newest,
                })
            } else {
                None
            };
            held.flight = ask;
            ask
        }
    }

    /// The page `ask` could not be read. The list stays open, and the page is
    /// asked for again when the view moves.
    pub(crate) fn fail(&mut self, ask: Ask) {
        let held = self.lists.get_mut(ask.list);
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
            let epoch = self.lists.get(list).epoch + 1;
            let tail = if self.facts.older(list) { PageTail::More } else { PageTail::End };
            *self.lists.get_mut(list) = Held::reset(tail, epoch);
        }
    }

    /// The daemon connection was lost, and with it the pages in flight.
    pub(crate) fn lost(&mut self) {
        for held in self.lists.as_muts() {
            held.flight = None;
            held.epoch += 1;
        }
    }

    /// Which generation of `list` the numbering of its entries is in, which
    /// changes when a rewrite or a lost connection ends a page's meaning.
    pub(crate) fn epoch(&self, list: List) -> u64 {
        self.lists.get(list).epoch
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
        self.lists.get_mut(list).land_around(
            self.facts.entries_mut(list),
            (list, total),
            entries,
            older,
        )
    }

    /// Whether `list` has older entries than the held ones, which a filter does
    /// not search because the window holds as many as it may.
    pub(crate) fn unsearched(&self, list: List) -> bool {
        self.lists.get(list).older && self.facts.entries(list).len() >= HELD
    }

    /// What the view needs to know of the entries of `list` not held.
    pub(crate) fn shape(&self, list: List) -> Shape<'_> {
        let held = self.lists.get(list);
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

#[cfg(test)]
mod tests;
