use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rawr_core::facts::{EntryId, EntryRole, Facts, List, Said, Way};

use super::{Ask, Gaps, HELD, History, LEAD_MIN, Lead, PAGE, PageTail, Reach, keep_only};

/// The tool call number `place` of a transcript.
fn said(place: usize) -> Said {
    Said {
        id: EntryId {
            line: u64::try_from(place).expect("a small number") * 100,
            index: 0,
        },
        at: None,
        text: format!("call {place}"),
        role: EntryRole::Tool {
            name: "Read".to_owned(),
        },
        more: None,
        call: None,
        result: None,
    }
}

fn world(count: usize) -> Vec<Said> {
    (0..count).map(said).collect()
}

/// The facts of a transcript read whole, which keep the entries `window`.
fn facts_of(all: &[Said], window: Range<usize>) -> Facts {
    Facts {
        activity: all[window].to_vec(),
        activity_total: all.len(),
        whole: true,
        ..Facts::default()
    }
}

/// What the daemon answers: the entries of `all` the ask names.
fn answer(all: &[Said], ask: Ask) -> (Vec<Said>, PageTail) {
    let tail = |has_more| {
        if has_more {
            PageTail::More
        } else {
            PageTail::End
        }
    };
    match ask.way {
        Way::Older => {
            let end = all.partition_point(|said| said.id < ask.at);
            let from = end.saturating_sub(ask.count);
            (all[from..end].to_vec(), tail(from > 0))
        }
        Way::Newer => {
            let from = all.partition_point(|said| said.id <= ask.at);
            let to = (from + ask.count).min(all.len());
            (all[from..to].to_vec(), tail(to < all.len()))
        }
    }
}

/// The view on the held entries `from` to `to`, by place among them.
fn view(history: &History, (from, to): (usize, usize), (below, above): (usize, usize)) -> Reach {
    let mine = &history.facts.activity;
    Reach {
        list: List::Activity,
        first: mine[to].id,
        last: mine[from].id,
        below,
        above,
        filtered: false,
        // The lead's 200 lines of one-line entries, at most.
        keep: (
            mine[from.saturating_sub(200)].id,
            mine[(to + 200).min(mine.len() - 1)].id,
        ),
    }
}

fn held(history: &History) -> usize {
    history.facts.activity.len()
}

#[test]
fn the_lead_is_the_lines_scrolled_either_way_lately() {
    let mut lead = Lead::default();
    let start = Instant::now();
    let at = |ms| start + Duration::from_millis(ms);
    assert_eq!(lead.lines(start), LEAD_MIN);
    for ms in 0..40 {
        lead.scrolled(-30, at(ms));
        lead.scrolled(30, at(ms));
    }
    assert_eq!(lead.lines(at(40)), 2400);
    // The first 20 ms are past the window of 250 ms.
    assert_eq!(lead.lines(at(270)), 60 * 20);
    assert_eq!(lead.lines(at(500)), LEAD_MIN);
}

#[test]
fn a_fast_scroll_asks_early() {
    let all = world(2400);
    let mut history = History::default();
    history.merge(facts_of(&all, 2100..2400));
    // The view moved 600 lines in the last 250 ms and holds 550 past its
    // bottom.
    let ask = history.settle(view(&history, (100, 110), (550, 100)), 600);
    assert_eq!(
        ask,
        Some(Ask {
            way: Way::Older,
            list: List::Activity,
            at: all[2100].id,
            count: PAGE,
        })
    );
}

#[test]
fn a_slow_scroll_asks_at_200_lines() {
    let all = world(2400);
    let mut history = History::default();
    history.merge(facts_of(&all, 2100..2400));
    // 20 lines moved, so the lead is the least, 200, and 250 are held.
    assert_eq!(
        history.settle(view(&history, (100, 110), (250, 100)), LEAD_MIN),
        None
    );
    assert!(
        history
            .settle(view(&history, (100, 110), (200, 100)), LEAD_MIN)
            .is_some()
    );
}

#[test]
fn one_page_of_a_list_is_in_flight_at_a_time() {
    let all = world(2400);
    let mut history = History::default();
    history.merge(facts_of(&all, 2100..2400));
    let near = view(&history, (0, 10), (0, 100));
    let ask = history.settle(near, LEAD_MIN).expect("a page is asked for");
    assert_eq!(history.settle(near, LEAD_MIN), None);
    let (entries, more) = answer(&all, ask);
    history.land(ask, entries, more);
    assert_eq!(held(&history), 400);
    assert!(
        history
            .settle(view(&history, (0, 10), (0, 100)), LEAD_MIN)
            .is_some()
    );
    // A connection lost takes the pages in flight with it.
    history.lost();
    assert!(
        history
            .settle(view(&history, (0, 10), (0, 100)), LEAD_MIN)
            .is_some()
    );
}

#[test]
fn showing_another_session_cuts_the_held_entries_back_to_the_facts() {
    let all = world(5000);
    let mut a = History::default();
    a.merge(facts_of(&all, 4700..5000));
    while held(&a) < HELD {
        let ask = a
            .settle(view(&a, (0, 39), (0, 1000)), LEAD_MIN)
            .expect("a page is asked for");
        let (entries, more) = answer(&all, ask);
        a.land(ask, entries, more);
    }
    let other = world(400);
    let mut b = History::default();
    b.merge(facts_of(&other, 100..400));
    let mut histories =
        HashMap::from([(PathBuf::from("a.jsonl"), a), (PathBuf::from("b.jsonl"), b)]);
    // The window shows B: A holds the facts' newest 300 and nothing else.
    keep_only(&mut histories, Path::new("b.jsonl"));
    let a = &histories[Path::new("a.jsonl")];
    let newest: Vec<_> = all[4700..].iter().map(|said| said.id).collect();
    let kept: Vec<_> = a.facts.activity.iter().map(|said| said.id).collect();
    assert_eq!(kept, newest);
    assert!(a.shape(List::Activity).gaps.is_empty());
    assert_eq!(a.shape(List::Activity).older, 4700);
    assert_eq!(held(&histories[Path::new("b.jsonl")]), 300);
    // Coming back to A pages again.
    let a = histories
        .get_mut(Path::new("a.jsonl"))
        .expect("history of A");
    let ask = a.settle(view(a, (0, 39), (0, 1000)), LEAD_MIN);
    assert_eq!(ask.map(|ask| ask.way), Some(Way::Older));
}

#[test]
fn a_filter_at_the_bound_neither_asks_for_a_page_again_nor_holds_more() {
    let all = world(5000);
    let mut history = History::default();
    history.merge(facts_of(&all, 4700..5000));
    let mut asked = Vec::new();
    // Every match is among the newest entries, as the view shows.
    loop {
        let newest = held(&history) - 1;
        let seen = Reach {
            filtered: true,
            ..view(&history, (newest - 9, newest), (0, 0))
        };
        let Some(ask) = history.settle(seen, LEAD_MIN) else {
            break;
        };
        assert!(!asked.contains(&ask.at), "asked twice for {:?}", ask.at);
        asked.push(ask.at);
        let (entries, more) = answer(&all, ask);
        let page = (entries[0].id, entries[entries.len() - 1].id);
        history.land(ask, entries, more);
        assert!(held(&history) <= HELD);
        // The page that landed stays.
        let mine = &history.facts.activity;
        assert!(mine.iter().any(|said| said.id == page.0));
        assert!(mine.iter().any(|said| said.id == page.1));
        assert!(asked.len() < 100);
    }
    assert_eq!(asked.len(), 27);
    assert_eq!(held(&history), HELD);
    assert!(history.unsearched(List::Activity));
}

#[test]
fn a_page_that_failed_leaves_the_list_open_until_the_view_moves() {
    let all = world(2400);
    let mut history = History::default();
    history.merge(facts_of(&all, 2100..2400));
    let near = view(&history, (0, 10), (0, 100));
    let ask = history.settle(near, LEAD_MIN).expect("a page is asked for");
    history.fail(ask);
    // The same view asks for nothing, and the list has not ended.
    assert_eq!(history.settle(near, LEAD_MIN), None);
    assert_eq!(history.shape(List::Activity).older, 2100);
    // Lines held past the view change as pages come, and entries do not
    // move it.
    assert_eq!(
        history.settle(view(&history, (0, 10), (0, 99)), LEAD_MIN),
        None
    );
    // The view moves to other entries, and the page is asked for again.
    let moved = view(&history, (1, 11), (0, 100));
    assert!(history.settle(moved, LEAD_MIN).is_some());
}

#[test]
fn a_page_at_the_start_ends_the_list() {
    let all = world(350);
    let mut history = History::default();
    history.merge(facts_of(&all, 50..350));
    let ask = history
        .settle(view(&history, (0, 10), (0, 100)), LEAD_MIN)
        .expect("a page is asked for");
    let (entries, more) = answer(&all, ask);
    assert_eq!(more, PageTail::End);
    history.land(ask, entries, more);
    assert_eq!(held(&history), 350);
    assert_eq!(
        history.settle(view(&history, (0, 10), (0, 100)), LEAD_MIN),
        None
    );
    assert_eq!(history.shape(List::Activity).older, 0);
}

#[test]
fn scrolling_far_back_holds_no_more_than_the_bound() {
    let all = world(5000);
    let mut history = History::default();
    history.merge(facts_of(&all, 4700..5000));
    let mut pages = 0;
    // The view stays at the oldest entries held, as it does while it
    // scrolls back as fast as pages come.
    loop {
        let seen = view(&history, (0, 39), (0, 1000));
        let Some(ask) = history.settle(seen, LEAD_MIN) else {
            break;
        };
        assert_eq!(ask.way, Way::Older);
        let (entries, more) = answer(&all, ask);
        history.land(ask, entries, more);
        pages += 1;
        let mine = &history.facts.activity;
        assert!(mine.len() <= HELD, "{} held", mine.len());
        // The newest 300 and the view stay.
        assert_eq!(mine.last().map(|said| said.id), Some(all[4999].id));
        assert!(mine.iter().any(|said| said.id == all[4700].id));
        assert!(mine.iter().any(|said| said.id == seen.first));
        assert!(mine.iter().any(|said| said.id == seen.last));
        assert!(pages < 100);
    }
    assert_eq!(held(&history), HELD);
    assert_eq!(history.facts.activity[0].id, all[0].id);
    assert_eq!(history.shape(List::Activity).older, 0);
}

#[test]
fn dropped_entries_load_again_when_the_view_comes_back() {
    let all = world(5000);
    let mut history = History::default();
    history.merge(facts_of(&all, 4700..5000));
    while let Some(ask) = history.settle(view(&history, (0, 39), (0, 1000)), LEAD_MIN) {
        let (entries, more) = answer(&all, ask);
        history.land(ask, entries, more);
    }
    let gap = |history: &History| history.lists[List::Activity.index()].gaps.clone();
    assert_eq!(gap(&history).len(), 1);
    // The view climbs to the newest entry below the gap.
    let mut pages = 0;
    while let Some((&newest, _)) = gap(&history).iter().next() {
        let mine = &history.facts.activity;
        let at = mine.partition_point(|said| said.id < newest);
        let seen = view(&history, (at - 39, at), (1000, 0));
        let ask = history.settle(seen, LEAD_MIN).expect("a page is asked for");
        assert_eq!((ask.way, ask.at), (Way::Newer, newest));
        let (entries, more) = answer(&all, ask);
        history.land(ask, entries, more);
        pages += 1;
        assert!(held(&history) <= HELD);
        assert!(pages < 100);
    }
    // The entries between are held again, one after another.
    let mine = &history.facts.activity;
    assert!(
        mine.windows(2)
            .all(|pair| pair[1].id.line == pair[0].id.line + 100)
    );
    assert_eq!(mine.last().map(|said| said.id), Some(all[4999].id));
    assert!(history.shape(List::Activity).gaps.is_empty());
}

#[test]
fn facts_that_slide_keep_the_entries_that_leave_them() {
    let all = world(400);
    let mut history = History::default();
    history.merge(facts_of(&all, 0..300));
    // A call arrives and one leaves the daemon's newest 300.
    let stale = history.merge(facts_of(&all, 1..301));
    assert_eq!(stale, Vec::new());
    assert_eq!(held(&history), 301);
    // A call whose result came later is changed, and its layout stale.
    let mut read = facts_of(&all, 1..301);
    read.activity[10].text = "changed".to_owned();
    assert_eq!(history.merge(read), [all[11].id]);
    assert_eq!(held(&history), 301);
    assert!(history.shape(List::Activity).gaps.is_empty());
}

#[test]
fn facts_that_share_no_entry_with_the_held_ones_leave_a_gap_to_fill() {
    let all = world(1000);
    let mut history = History::default();
    history.merge(facts_of(&all, 0..300));
    history.merge(facts_of(&all, 700..1000));
    assert_eq!(held(&history), 600);
    let ask = history
        .settle(view(&history, (290, 299), (1000, 0)), LEAD_MIN)
        .expect("a page is asked for");
    assert_eq!((ask.way, ask.at), (Way::Newer, all[299].id));
    let (entries, more) = answer(&all, ask);
    history.land(ask, entries, more);
    assert_eq!(held(&history), 700);
    // Four more pages follow: three of the missing entries, and one that
    // finds the held ones next to its last.
    let mut pages = 0;
    while !history.shape(List::Activity).gaps.is_empty() {
        let ask = history
            .settle(view(&history, (290, 299), (1000, 0)), LEAD_MIN)
            .expect("a page is asked for");
        let (entries, more) = answer(&all, ask);
        history.land(ask, entries, more);
        pages += 1;
        assert!(pages < 10);
    }
    assert_eq!(pages, 4);
    assert_eq!(held(&history), 1000);
    assert!(history.shape(List::Activity).gaps.is_empty());
}

#[test]
fn a_session_that_goes_on_never_pushes_the_held_entries_past_the_bound() {
    let all = world(4000);
    let mut history = History::default();
    for from in (0..=3700).step_by(100) {
        history.merge(facts_of(&all, from..from + 300));
        assert!(held(&history) <= HELD, "{} held", held(&history));
    }
    let mine = &history.facts.activity;
    assert_eq!(mine.last().map(|said| said.id), Some(all[3999].id));
    assert!(mine.iter().any(|said| said.id == all[3700].id));
}

#[test]
fn a_gap_between_two_whole_readings_counts_the_entries_missing() {
    let all = world(1000);
    let whole = |window: Range<usize>, total: usize| Facts {
        activity: all[window].to_vec(),
        activity_total: total,
        whole: true,
        ..Facts::default()
    };
    let mut history = History::default();
    history.merge(whole(100..400, 400));
    history.merge(whole(700..1000, 1000));
    // 600 came since the first reading, and the second holds 300 of them.
    assert_eq!(
        history.shape(List::Activity).gaps,
        &Gaps::from([(all[399].id, 300)])
    );
    // The 100 older entries not held are counted too.
    assert_eq!(history.shape(List::Activity).older, 100);
}

#[test]
fn a_trim_keeps_the_entry_a_page_in_flight_reads_from() {
    let all = world(5000);
    let mut history = History::default();
    history.merge(facts_of(&all, 0..300));
    let ask = history
        .settle(view(&history, (0, 9), (0, 1000)), LEAD_MIN)
        .expect("a page is asked for");
    assert_eq!(ask.at, all[0].id);
    // The view moves up the list while the page is in flight, and facts
    // pile entries on until the oldest ones, far from the view, go.
    assert_eq!(
        history.settle(view(&history, (250, 259), (1000, 0)), LEAD_MIN),
        None
    );
    for from in (100..=3000).step_by(100) {
        history.merge(facts_of(&all, from..from + 300));
        assert!(held(&history) <= HELD);
    }
    let mine = &history.facts.activity;
    assert_eq!(mine[0].id, all[0].id, "the oldest entry stays");
    assert!(mine.len() > 2800);
}

#[test]
fn a_transcript_written_again_starts_over() {
    let all = world(400);
    let mut history = History::default();
    history.merge(facts_of(&all, 100..400));
    let ask = history
        .settle(view(&history, (0, 10), (0, 100)), LEAD_MIN)
        .expect("a page is asked for");
    let again = world(50);
    let stale = history.merge(facts_of(&again, 0..50));
    assert_eq!(stale.len(), 300);
    assert_eq!(held(&history), 50);
    // The page asked for in the old numbering is nobody's answer now.
    let (entries, more) = answer(&all, ask);
    assert_eq!(history.land(ask, entries, more), Vec::new());
    assert_eq!(held(&history), 50);
}

#[test]
fn an_answer_to_an_earlier_ask_is_ignored_after_a_rewrite() {
    let all = world(400);
    let mut history = History::default();
    history.merge(facts_of(&all, 100..400));
    let first = history
        .settle(view(&history, (0, 10), (0, 100)), LEAD_MIN)
        .expect("a page is asked for");
    // The transcript is written again, and the new numbering gets its own
    // ask.
    history.merge(facts_of(&world(400), 0..300));
    let second = history
        .settle(view(&history, (0, 10), (0, 100)), LEAD_MIN)
        .expect("a page is asked for");
    assert_ne!((first.way, first.at), (second.way, second.at));
    // The answer to the first ask comes late: nothing changes.
    let (entries, more) = answer(&all, first);
    assert_eq!(history.land(first, entries, more), Vec::new());
    assert_eq!(held(&history), 300);
    assert_eq!(
        history.settle(view(&history, (0, 10), (0, 100)), LEAD_MIN),
        None
    );
    // The answer to the second lands.
    let (entries, more) = answer(&world(400), second);
    history.land(second, entries, more);
    assert_eq!(held(&history), 300);
}

#[test]
fn a_page_nobody_asked_for_is_ignored() {
    let all = world(400);
    let mut history = History::default();
    history.merge(facts_of(&all, 100..400));
    let ask = Ask {
        way: Way::Older,
        list: List::Activity,
        at: all[100].id,
        count: PAGE,
    };
    assert_eq!(
        history.land(ask, all[..100].to_vec(), PageTail::More),
        Vec::new()
    );
    assert_eq!(held(&history), 300);
}

#[test]
fn the_entries_not_held_are_counted() {
    let all = world(2400);
    let mut history = History::default();
    history.merge(facts_of(&all, 2100..2400));
    assert_eq!(history.shape(List::Activity).older, 2100);
    assert_eq!(history.facts.total(List::Activity), 2400);
}

/// The held entries of the newest 300 of 5,800 calls, as a window starts.
fn long_history() -> (Vec<Said>, History) {
    let all = world(5800);
    let mut history = History::default();
    history.merge(facts_of(&all, 5500..5800));
    (all, history)
}

/// The entries held, the missing ones in the gaps and the older ones.
fn counted(history: &History) -> usize {
    let shape = history.shape(List::Activity);
    held(history) + shape.gaps.values().sum::<usize>() + shape.older
}

/// A read of the entries `window` of `all`, which counts `total` of
/// them so far and is not whole.
fn partial_of(all: &[Said], window: Range<usize>, total: usize) -> Facts {
    Facts {
        activity: all[window].to_vec(),
        activity_total: total,
        whole: false,
        ..Facts::default()
    }
}

#[test]
fn a_read_of_the_newest_part_leaves_the_facts_true_and_the_labels_whole() {
    let all = world(5801);
    let mut history = History::default();
    history.merge(facts_of(&all[..5800], 5500..5800));
    history.merge(partial_of(&all, 5700..5801, 101));
    // The facts are what the daemon sent.
    assert!(!history.facts.whole);
    assert_eq!(history.facts.total(List::Activity), 101);
    assert_eq!(history.facts.activity.last(), all.last());
    // The labels keep the whole read's counts, with no plus.
    let (counts, partial) = history.counts();
    assert_eq!(counts.activity, 5800);
    assert!(!partial);
    // A whole read replaces them.
    history.merge(facts_of(&all, 5501..5801));
    assert_eq!(history.counts().0.activity, 5801);
    // A read of the newest part that counts more than the whole read
    // shows its own count.
    history.merge(partial_of(&all, 5700..5801, 6000));
    assert_eq!(history.counts().0.activity, 6000);
}

#[test]
fn a_rewrite_makes_the_counts_of_the_whole_read_stale() {
    let all = world(5800);
    let mut history = History::default();
    history.merge(facts_of(&all, 5500..5800));
    // The transcript is written again, and its newest part numbers lower.
    history.merge(partial_of(&all, 0..100, 100));
    let (counts, partial) = history.counts();
    assert_eq!(counts.activity, 100);
    assert!(partial);
}

#[test]
fn a_page_far_from_the_held_entries_has_a_gap_on_each_side() {
    let (all, mut history) = long_history();
    history.land_around(List::Activity, all[100..200].to_vec(), PageTail::More);
    assert_eq!(held(&history), 400);
    let shape = history.shape(List::Activity);
    // The page's newest entry has the gap above it, and the entries older
    // than the page are the ones counted before it.
    let keys: Vec<EntryId> = shape.gaps.keys().copied().collect();
    assert_eq!(keys, [all[199].id]);
    assert!(shape.older.abs_diff(100) < 5, "{}", shape.older);
    // Every entry of the session is counted once, as before.
    assert_eq!(counted(&history), 5800);
}

#[test]
fn a_page_that_reaches_the_first_entry_leaves_none_older() {
    let (all, mut history) = long_history();
    history.land_around(List::Activity, all[..100].to_vec(), PageTail::End);
    let shape = history.shape(List::Activity);
    assert_eq!(shape.older, 0);
    assert_eq!(shape.gaps.get(&all[99].id), Some(&5400));
    assert_eq!(counted(&history), 5800);
}

#[test]
fn a_page_that_overlaps_the_held_edge_leaves_no_gap_there() {
    let (all, mut history) = long_history();
    history.land_around(List::Activity, all[5450..5550].to_vec(), PageTail::More);
    assert_eq!(held(&history), 350);
    let shape = history.shape(List::Activity);
    assert!(shape.gaps.is_empty(), "{:?}", shape.gaps);
    assert_eq!(shape.older, 5450);
    // The same page again changes nothing.
    history.land_around(List::Activity, all[5450..5550].to_vec(), PageTail::More);
    assert_eq!(held(&history), 350);
    assert!(history.shape(List::Activity).gaps.is_empty());
}

#[test]
fn a_page_inside_a_gap_splits_it_and_the_counts_stay_whole() {
    let (all, mut history) = long_history();
    history.land_around(List::Activity, all[100..200].to_vec(), PageTail::More);
    history.land_around(List::Activity, all[3000..3100].to_vec(), PageTail::More);
    assert_eq!(held(&history), 500);
    let shape = history.shape(List::Activity);
    let keys: Vec<EntryId> = shape.gaps.keys().copied().collect();
    assert_eq!(keys, [all[199].id, all[3099].id]);
    assert_eq!(counted(&history), 5800);
    // The bigger share of what was missing is where there is more of the
    // transcript.
    assert!(shape.gaps[&all[3099].id] > 2000, "{:?}", shape.gaps);
}

#[test]
fn a_page_across_a_gap_edge_moves_the_gap_to_its_far_end() {
    let (all, mut history) = long_history();
    history.land_around(List::Activity, all[..100].to_vec(), PageTail::End);
    // 10 held entries and 10 fresh ones above them.
    history.land_around(List::Activity, all[90..110].to_vec(), PageTail::More);
    let shape = history.shape(List::Activity);
    assert_eq!(shape.gaps.get(&all[109].id), Some(&5390));
    assert_eq!(shape.gaps.get(&all[99].id), None);
    assert_eq!(counted(&history), 5800);
}

#[test]
fn a_page_counts_how_many_of_its_entries_were_not_held() {
    let (all, mut history) = long_history();
    let (_, fresh) = history.land_around(List::Activity, all[5450..5550].to_vec(), PageTail::More);
    assert_eq!(fresh, 50);
    let (_, fresh) = history.land_around(List::Activity, all[5450..5550].to_vec(), PageTail::More);
    assert_eq!(fresh, 0);
    let (_, fresh) = history.land_around(List::Activity, all[100..200].to_vec(), PageTail::More);
    assert_eq!(fresh, 100);
}

#[test]
fn older_entries_the_daemon_reports_count_as_at_least_one() {
    // Not every line is read, and the counts so far equal the entries held.
    let mut history = History::default();
    history.merge(Facts {
        activity: world(300),
        activity_total: 300,
        whole: false,
        ..Facts::default()
    });
    assert_eq!(history.shape(List::Activity).older, 1);
}

#[test]
fn a_lost_connection_is_a_different_epoch() {
    let (_, mut history) = long_history();
    let before = history.epoch(List::Activity);
    history.lost();
    assert_ne!(history.epoch(List::Activity), before);
}
