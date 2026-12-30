//! Per-list held transcript entries, gap accounting, and window trimming.

use std::{collections::BTreeMap, mem};

use rawr_core::facts::{EntryId, KEEP, List, Said, Way};

use super::{Ask, Gaps, HELD, LEAD_MIN, NEAR, PageTail, Reach};

#[derive(Debug)]
pub(super) struct Held {
    pub(super) gaps: Gaps,
    /// Whether entries older than the oldest held exist.
    pub(super) older: bool,
    /// The page asked for and not yet answered.
    pub(super) flight: Option<Ask>,
    /// Where the last frame left the view.
    pub(super) view: Option<Reach>,
    /// The entries in view when the last page failed, so the window asks again
    /// only once the view has moved to others.
    pub(super) stalled: Option<(EntryId, EntryId)>,
    /// The entries the facts counted when they were last read whole.
    seen: Option<usize>,
    /// How many times what a page in flight reads from was lost: a rewrite of
    /// the transcript, or the daemon's connection. A jump asked for before
    /// one reads the old numbering.
    pub(super) epoch: u64,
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

impl Held {
    pub(super) fn reset(tail: PageTail, epoch: u64) -> Self {
        Self {
            older: tail == PageTail::More,
            epoch,
            ..Self::default()
        }
    }

    /// Whether `ask` is the page in flight: the same way, from the same entry.
    pub(super) fn asked(&self, ask: Ask) -> bool {
        self.flight
            .is_some_and(|flight| (flight.way, flight.at) == (ask.way, ask.at))
    }

    /// Joins the facts' `incoming` entries to the `kept` ones, which are the
    /// facts' earlier and the pages'. `older` is whether the facts say entries
    /// older than theirs exist, and `total` how many entries they count when
    /// they are read whole.
    pub(super) fn take(
        &mut self,
        kept: Vec<Said>,
        incoming: Vec<Said>,
        (older, total): (bool, Option<usize>),
        stale: &mut Vec<EntryId>,
    ) -> Vec<Said> {
        let before = mem::replace(&mut self.seen, total);
        match (
            kept.last().map(|said| said.id),
            incoming.last().map(|said| said.id),
        ) {
            (None, Some(_) | None) => {
                self.gaps.clear();
                self.older = older;
                incoming
            }
            (Some(_), None) => {
                if !older {
                    self.older = false;
                }
                kept
            }
            (Some(newest_held), Some(newest_new)) if newest_new < newest_held => {
                // A transcript written again numbers its entries again.
                stale.extend(kept.iter().map(|said| said.id));
                self.gaps.clear();
                self.older = older;
                // A page in flight reads the old numbering.
                self.flight = None;
                self.epoch += 1;
                self.view = None;
                self.stalled = None;
                incoming
            }
            (Some(newest_held), Some(_)) => {
                if !older {
                    self.older = false;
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
                // Facts that share no entry with the held ones may leave
                // entries between them, which a page will tell.
                if !shared && oldest_new.is_some_and(|oldest| oldest > newest_held) {
                    // Two readings of the whole transcript tell how many are
                    // between.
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
        }
    }

    /// Joins the page `entries`, the answer to `ask`, to `mine`.
    pub(super) fn land(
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
        let added = collect_fresh(mine, entries, &mut stale);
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
    pub(super) fn land_around(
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
        let older_held = below
            .checked_sub(1)
            .and_then(|at| mine.get(at))
            .map(|said| said.id);
        let newer_held = mine.get(end).map(|said| said.id);
        let fresh = collect_fresh(mine, entries, &mut stale);
        let fresh_in = |from: Option<EntryId>, to: Option<EntryId>| {
            fresh
                .iter()
                .filter(|said| {
                    from.is_none_or(|from| said.id > from) && to.is_none_or(|to| said.id < to)
                })
                .count()
        };
        let spanned = mine.get(below..end).unwrap_or_default();
        let first_held = spanned.first().is_some_and(|said| said.id == first);
        let last_held = spanned.last().is_some_and(|said| said.id == last);
        if spanned.is_empty() {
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
        } else if let Some((newest_inside, between)) = spanned.split_last() {
            let oldest_inside = between.first().unwrap_or(newest_inside).id;
            let newest_inside = newest_inside.id;
            // The page reaches held entries, which close the gaps it spans.
            if !first_held && let Some(newest) = older_held {
                let missing = self.gaps.get(&newest).copied().unwrap_or(0);
                let filled = fresh_in(None, Some(oldest_inside));
                self.gaps.insert(newest, missing.saturating_sub(filled));
            }
            for held in between {
                self.gaps.remove(&held.id);
            }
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
            if let Some(slot) = gone.get_mut(at) {
                *slot = true;
            }
        }
        // The entries left, and a gap after the newest of those below each run
        // dropped, which takes in the gaps inside the run.
        let mut kept: Vec<Said> = Vec::with_capacity(len);
        let mut dropped = 0;
        for (said, is_gone) in mem::take(mine).into_iter().zip(gone) {
            if is_gone {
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

/// Attaches newly arrived tool results onto held entries and returns the
/// entries that were not already held.
fn collect_fresh(mine: &mut [Said], entries: Vec<Said>, stale: &mut Vec<EntryId>) -> Vec<Said> {
    let mut fresh = Vec::new();
    for said in entries {
        match mine.binary_search_by_key(&said.id, |held| held.id) {
            // The facts' entry is the live one, unless it lacks a result.
            Ok(at) => {
                if let Some(held) = mine.get_mut(at)
                    && held.result.is_none()
                    && said.result.is_some()
                {
                    stale.push(said.id);
                    *held = said;
                }
            }
            Err(_) => fresh.push(said),
        }
    }
    fresh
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
