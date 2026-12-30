use std::ops::Range;

use insta::assert_snapshot;
use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
use rawr_core::facts::{EntryId, List, Outcome, Said, Way};

use super::{LEFT, Rig, call, calls, read_args};
use crate::{
    history::{PAGE, PageTail},
    layouts::Layouts,
    state::{Focus, Target, Under},
    view::entries::{Placed, Source, said, within},
};

/// What the daemon answers to the older page `ask`, from calls `places`.
fn older_page(places: Range<usize>, texts: impl Fn(usize) -> String) -> Vec<Said> {
    places.map(|place| call(place, &texts(place))).collect()
}

/// Draws a frame and answers the page the view asks for from `all`, as the
/// daemon does. Whether it asked for one.
fn load_older(rig: &mut Rig, all: &[Said]) -> bool {
    rig.frame();
    let Some(ask) = rig.reach.and_then(|reach| rig.history.settle(reach, 200)) else {
        return false;
    };
    let end = all.partition_point(|said| said.id < ask.at);
    let from = end.saturating_sub(PAGE);
    let tail = if from > 0 { PageTail::More } else { PageTail::End };
    rig.history.land(ask, all[from..end].to_vec(), tail);
    true
}

#[test]
fn the_view_waits_at_the_oldest_held_entry_for_its_page() {
    let mut rig = Rig::with(calls(1000..1300, 2400));
    rig.scroll(100_000);
    let shown = rig.entries();
    // The oldest held entry is the last row, with nothing drawn below it.
    assert_eq!(read_args(&shown).last().copied(), Some("file-1000.rs"));
    let reach = rig.reach.expect("the view shows entries");
    assert_eq!(reach.below, 0);
    let ask = rig.history.settle(reach, 200).expect("a page is asked for");
    assert_eq!(
        (ask.way, ask.at),
        (Way::Older, rig.history.facts.activity[0].id)
    );
    // The reader scrolls on while the page is in flight, and nothing moves.
    rig.scroll(100_000);
    assert_eq!(rig.entries(), shown);
    // The page lands, and the view moves on.
    let page = older_page(900..1000, |place| format!("file-{place}.rs"));
    rig.history.land(ask, page, PageTail::More);
    rig.scroll(100_000);
    let shown = rig.entries();
    assert_eq!(read_args(&shown).last().copied(), Some("file-900.rs"));
}

#[test]
fn the_view_does_not_draw_across_a_gap() {
    let mut rig = Rig::with(calls(1000..1300, 5000));
    // The facts of the newest 300 come, with the entries between not held.
    rig.history.merge(calls(4700..5000, 5000));
    assert_eq!(rig.history.shape(List::Activity).gaps.len(), 1);
    rig.scroll(100_000);
    let shown = rig.entries();
    let args = read_args(&shown);
    assert_eq!(args.last().copied(), Some("file-4700.rs"));
    assert!(args.iter().all(|&arg| arg != "file-1299.rs"), "{args:?}");
    let reach = rig.reach.expect("the view shows entries");
    assert_eq!(reach.below, 0);
    let ask = rig.history.settle(reach, 200).expect("a page is asked for");
    assert_eq!((ask.way, ask.at), (Way::Older, call(4700, "").id));
}

#[test]
fn a_filter_shows_the_held_matches_and_pages_load_as_the_view_nears_the_last() {
    let text = |place: usize| {
        if place.is_multiple_of(10) {
            format!("cargo test {place}")
        } else {
            format!("ls {place}")
        }
    };
    let mut facts = calls(1000..1300, 2400);
    for said in &mut facts.activity {
        said.text = text(usize::try_from(said.id.line / 100).expect("a small number"));
    }
    let mut rig = Rig::with(facts);
    rig.app.view.filters[Focus::Session.index()] = "cargo".to_owned();
    let shown = rig.entries();
    let args = read_args(&shown);
    assert!(
        args.iter().all(|arg| arg.starts_with("cargo test ")),
        "{args:?}"
    );
    assert!(args.len() > 5);
    rig.scroll(100_000);
    let shown = rig.entries();
    assert_eq!(read_args(&shown).last().copied(), Some("cargo test 1000"));
    let reach = rig.reach.expect("the view shows entries");
    let ask = rig.history.settle(reach, 200).expect("a page is asked for");
    assert_eq!(ask.way, Way::Older);
    // Older matches appear as the reader scrolls on.
    rig.history
        .land(ask, older_page(900..1000, text), PageTail::More);
    rig.scroll(100_000);
    let shown = rig.entries();
    assert_eq!(read_args(&shown).last().copied(), Some("cargo test 900"));
}

#[test]
fn the_lead_keeps_entries_by_their_lines() {
    let id = |place: u64| EntryId {
        line: place,
        index: 0,
    };
    // Ten entries of five lines, newest first, the view on the sixth
    // newest.
    let placed: Vec<Placed> = (0..10_u64)
        .rev()
        .enumerate()
        .map(|(at, place)| Placed {
            index: usize::try_from(place).expect("a small number"),
            id: id(place),
            open: false,
            run: 0,
            start: at * 5,
            height: 5,
        })
        .collect();
    // Seven lines past the view take two entries each way, not seven.
    assert_eq!(within(&placed, (id(4), id(4)), 7), (id(2), id(6)));
    assert_eq!(within(&placed, (id(4), id(4)), 0), (id(4), id(4)));
    // The ends of the list stop it.
    assert_eq!(within(&placed, (id(1), id(0)), 100), (id(0), id(9)));
}

#[test]
fn a_filter_without_a_match_pages_to_the_bound_and_then_says_so() {
    let all: Vec<Said> = (0..5000)
        .map(|place| call(place, &format!("file-{place}.rs")))
        .collect();
    let mut rig = Rig::with(calls(4700..5000, 5000));
    rig.app.view.filters[Focus::Session.index()] = "nothing".to_owned();
    let mut pages = 0;
    while load_older(&mut rig, &all) {
        pages += 1;
        assert!(rig.history.facts.activity.len() <= 3000);
        assert!(pages < 100, "pages keep coming");
    }
    // 2,700 entries more than the newest 300, a page of 100 at a time.
    assert_eq!(pages, 27);
    assert_snapshot!("filter_no_match_unsearched", rig.screen());
}

#[test]
fn a_filter_whose_matches_are_the_newest_stops_at_the_bound() {
    let all: Vec<Said> = (0..5000)
        .map(|place| call(place, &format!("file-{place}.rs")))
        .collect();
    let mut rig = Rig::with(calls(4700..5000, 5000));
    // The calls 4900 to 4999 match, and nothing older that is held.
    rig.app.view.filters[Focus::Session.index()] = "file-49".to_owned();
    let mut pages = 0;
    while load_older(&mut rig, &all) {
        pages += 1;
        assert!(rig.history.facts.activity.len() <= 3000);
        assert!(pages < 100, "pages keep coming");
    }
    assert_eq!(pages, 27);
    assert_eq!(rig.history.facts.activity.len(), 3000);
    rig.scroll(100_000);
    assert_snapshot!("filter_newest_matches_unsearched_tail", rig.screen());
}

#[test]
fn the_scrollbar_counts_the_entries_not_held_as_tall_as_those_held() {
    let mut rig = Rig::with(calls(1000..1300, 2400));
    let path = rig.app.current().expect("a session").transcript.clone();
    let mut layouts = Layouts::default();
    layouts.show(&path, 100);
    let bar = |rig: &Rig, layouts: &mut Layouts| {
        let source = Source {
            list: List::Activity,
            entries: &rig.history.facts.activity,
            shape: rig.history.shape(List::Activity),
            unsearched: false,
        };
        said(&rig.app, layouts, None, source, 100, 20).body.bar
    };
    // 300 held, one line each, and 2,100 not held at the same height.
    assert_eq!(bar(&rig, &mut layouts), (0, 2400));
    rig.scroll(10);
    assert_eq!(bar(&rig, &mut layouts), (10, 2400));
    // A page lands: the thumb's length does not change.
    rig.scroll(100_000);
    rig.frame();
    let ask = rig
        .history
        .settle(rig.reach.expect("the view shows entries"), 200)
        .expect("a page is asked for");
    assert_eq!(ask.way, Way::Older);
    let page = older_page(900..1000, |place| format!("file-{place}.rs"));
    rig.history.land(ask, page, PageTail::More);
    assert_eq!(bar(&rig, &mut layouts).1, 2400);
}

#[test]
fn hovering_and_scrolling_lay_nothing_out_again() {
    let mut rig = Rig::new(3000);
    rig.draw();
    assert_eq!(rig.laid(), 3000);
    for place in [2999, 2000, 17] {
        rig.app.hover = Some(Target::Entry(rig.history.facts.activity[place].id));
        rig.draw();
    }
    rig.scroll(40);
    rig.draw();
    rig.scroll(-10);
    rig.draw();
    assert_eq!(rig.laid(), 3000);
}

#[test]
fn opening_an_entry_lays_out_that_entry() {
    let mut rig = Rig::new(3000);
    rig.draw();
    let click = MouseEvent {
        kind: MouseEventKind::Down(LEFT),
        column: 20,
        row: 20,
        modifiers: KeyModifiers::NONE,
    };
    let under = Under {
        target: Some(Target::Entry(rig.history.facts.activity[2990].id)),
        ..Under::default()
    };
    rig.app.on_mouse(click, under);
    rig.draw();
    assert_eq!(rig.laid(), 3001);
    rig.draw();
    assert_eq!(rig.laid(), 3001);
}

#[test]
fn a_width_change_lays_out_every_entry_again_once() {
    let mut rig = Rig::new(3000);
    rig.draw();
    rig.terminal.backend_mut().resize(100, 40);
    rig.app.cols = 100;
    rig.draw();
    assert_eq!(rig.laid(), 6000);
    rig.draw();
    assert_eq!(rig.laid(), 6000);
}

#[test]
fn a_changed_entry_is_laid_out_again_and_a_kept_one_is_not() {
    let mut rig = Rig::new(300);
    rig.draw();
    // The daemon's facts, with the result of the newest call now read.
    let mut read = rig.history.facts.clone();
    read.activity[299].result = Some(Outcome {
        text: "ok".to_owned(),
        error: false,
    });
    let changed = read.activity[299].id;
    let stale = rig.history.merge(read);
    assert_eq!(stale, [changed]);
    let path = rig.app.current().expect("a session").transcript.clone();
    rig.app.layouts.forget(&path, &stale);
    rig.draw();
    assert_eq!(rig.laid(), 301);
}

#[test]
fn a_new_entry_above_the_view_moves_nothing() {
    let mut still = Rig::new(300);
    let mut busy = Rig::new(300);
    for rig in [&mut still, &mut busy] {
        rig.scroll(40);
        rig.draw();
    }
    // The same wheel step, with and without a call arriving in its frame.
    still.scroll(2);
    busy.scroll(2);
    busy.history.facts.activity.push(call(300, "file-new.rs"));
    let shown = still.entries();
    assert_eq!(read_args(&shown).first().copied(), Some("file-257.rs"));
    assert_eq!(busy.entries(), shown);
}

#[test]
fn a_view_whose_entry_is_gone_stays_at_the_nearest_newer_one() {
    let mut rig = Rig::new(300);
    rig.scroll(42);
    let shown = rig.entries();
    assert_eq!(read_args(&shown).first().copied(), Some("file-257.rs"));
    // The entry the view is anchored in goes, as when the daemon's facts
    // keep fewer of the older entries, or a filter hides it.
    rig.history.facts.activity.remove(257);
    let shown = rig.entries();
    assert_eq!(read_args(&shown).first().copied(), Some("file-258.rs"));
}

#[test]
fn a_wheel_step_counts_when_the_anchor_entry_is_gone() {
    let mut rig = Rig::new(300);
    rig.scroll(42);
    let shown = rig.entries();
    assert_eq!(read_args(&shown).first().copied(), Some("file-257.rs"));
    // The entry goes in the frame the wheel steps 2 lines: the view stays
    // at the nearest newer entry, 41 lines down, and then moves the 2.
    rig.history.facts.activity.remove(257);
    rig.scroll(2);
    let shown = rig.entries();
    assert_eq!(read_args(&shown).first().copied(), Some("file-255.rs"));
}

#[test]
fn an_unscrolled_list_follows_the_newest_entry() {
    let mut rig = Rig::new(300);
    assert_eq!(
        read_args(&rig.entries()).first().copied(),
        Some("file-299.rs")
    );
    rig.history.facts.activity.push(call(300, "file-new.rs"));
    assert_eq!(
        read_args(&rig.entries()).first().copied(),
        Some("file-new.rs")
    );
}
