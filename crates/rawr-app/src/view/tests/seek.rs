use std::{
    path::{Path, PathBuf},
    time::Instant,
};

use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
use rawr_core::{
    facts::{EntryId, List, Said, Way},
    protocol::ToDaemon,
};

use super::{LEFT, Rig, at, call, calls, read_args};
use crate::{
    history::{Gaps, PAGE, PageTail, Shape},
    state::{App, Tab, Target, Under},
    view::{
        Filtering,
        entries::{Placed, seek_byte, seek_line},
    },
};

/// The transcript of every session the fixtures make.
const TRANSCRIPT: &str = "/work/shop/session.jsonl";

/// Takes a pending jump request and unpacks [`ToDaemon::Around`] into
/// `(path, list, at, ask)`.
fn take_around(app: &mut App, epoch: u64) -> Option<(PathBuf, List, u64, u64)> {
    let message = app.take_jump(|_, _| epoch)?;
    let ToDaemon::Around {
        path,
        list,
        at,
        count,
        ask,
    } = message
    else {
        panic!("expected ToDaemon::Around, got {message:?}");
    };
    assert_eq!(count, PAGE);
    Some((path, list, at, ask))
}

#[test]
fn dragging_to_the_bottom_of_a_long_session_asks_around_as_it_goes_and_no_page_between() {
    // The newest 300 of 5,800 calls, as a window starts.
    let all: Vec<Said> = (0..5800)
        .map(|place| call(place, &format!("file-{place}.rs")))
        .collect();
    let mut rig = Rig::with(calls(5500..5800, 5800));
    let t0 = Instant::now();
    rig.app.now = t0;
    rig.draw();
    let mut asked = rig.asks();
    let epoch = rig.history.epoch(List::Activity);
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    let mut sent = Vec::new();
    for row in 1..track.area.height {
        rig.pointer(MouseEventKind::Drag(LEFT), x, y + row);
        rig.draw();
        asked.extend(rig.asks());
        sent.extend(take_around(&mut rig.app, epoch));
    }
    rig.pointer(MouseEventKind::Up(LEFT), x, y + track.area.height - 1);
    rig.draw();
    asked.extend(rig.asks());
    sent.extend(take_around(&mut rig.app, epoch));
    // The first place no held entry covers is asked for at once, and the
    // places the thumb passes on its way wait for the answer.
    assert_eq!(sent.len(), 1, "{sent:?}");
    let (first_path, first_list, first_at, first_ask) = &sent[0];
    assert_eq!(
        (*first_list, *first_ask, first_path.as_path()),
        (List::Activity, 1, Path::new(TRANSCRIPT))
    );
    assert!((500_000..550_000).contains(first_at), "{first_at}");
    assert_eq!(asked, [], "no page is asked for on the way");
    let path = Path::new(TRANSCRIPT);
    assert!(rig.app.expects(path, List::Activity, *first_ask, epoch));
    assert!(!rig.app.expects(path, List::Activity, *first_ask + 1, epoch));
    // The first answer lands, and the view shows its place.
    let near = usize::try_from(*first_at / 100).expect("a small number");
    let (_, fresh) = rig.history.land_around(
        List::Activity,
        all[near - 50..near + 50].to_vec(),
        PageTail::More,
    );
    rig.app.arrive(all[near].id, fresh);
    let shown = rig.entries();
    let expected = format!("file-{near}.rs");
    assert_eq!(read_args(&shown).first().copied(), Some(expected.as_str()));
    // The thumb stood on the bottom of the track all the while: its place
    // is found and asked for next, the newest, the start of the transcript.
    rig.draw();
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    let (_, _, last_at, last_ask) =
        take_around(&mut rig.app, epoch).expect("a jump to the newest place");
    assert_eq!(last_ask, 2);
    assert!(last_at < 20_000, "{last_at}");
    assert_eq!(take_around(&mut rig.app, epoch), None);
    // Its answer: the first 100 calls, and the start of the transcript
    // among them.
    let (_, fresh) = rig
        .history
        .land_around(List::Activity, all[..100].to_vec(), PageTail::End);
    rig.app.arrive(all[0].id, fresh);
    let shown = rig.entries();
    let args = read_args(&shown);
    assert_eq!(args.last().copied(), Some("file-0.rs"));
    assert!(args.iter().all(|&arg| arg != "file-5799.rs"), "{args:?}");
    // The gaps the pages left are filled as any gap is: from the newest
    // entry of the page, upward.
    let next = rig.asks();
    assert_eq!(next.len(), 1);
    assert_eq!((next[0].way, next[0].at), (Way::Newer, all[99].id));
}

#[test]
fn a_drag_through_three_places_not_held_asks_for_the_first_then_the_newest() {
    let all: Vec<Said> = (0..5800)
        .map(|place| call(place, &format!("file-{place}.rs")))
        .collect();
    let mut rig = Rig::with(calls(5500..5800, 5800));
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    let mut sent = Vec::new();
    let mut drag_to = |row: u16| {
        rig.pointer(MouseEventKind::Drag(LEFT), x, y + row);
        rig.draw();
        sent.extend(take_around(&mut rig.app, epoch));
        // Never more than one is in flight.
        assert_eq!(take_around(&mut rig.app, epoch), None, "row {row}");
    };
    drag_to(3);
    drag_to(8);
    drag_to(14);
    assert_eq!(sent.len(), 1, "{sent:?}");
    let (_, _, first_at, first_ask) = sent.remove(0);
    // The first answer lands while the thumb is held at the third place.
    let near = usize::try_from(first_at / 100).expect("a small number");
    let (_, fresh) = rig.history.land_around(
        List::Activity,
        all[near - 50..near + 50].to_vec(),
        PageTail::More,
    );
    rig.app.arrive(all[near].id, fresh);
    rig.draw();
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    let (_, _, newest_at, newest_ask) =
        take_around(&mut rig.app, epoch).expect("a jump to the newest place");
    assert_eq!(newest_ask, first_ask + 1);
    assert!(newest_at < first_at, "{newest_at} {first_at}");
    assert_eq!(take_around(&mut rig.app, epoch), None);
}

#[test]
fn a_thumb_glides_to_its_new_row_after_a_page_lands() {
    let all: Vec<Said> = (0..5800)
        .map(|place| call(place, &format!("file-{place}.rs")))
        .collect();
    let mut rig = Rig::with(calls(5500..5800, 5800));
    let t0 = Instant::now();
    rig.app.now = t0;
    rig.draw();
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    rig.pointer(MouseEventKind::Drag(LEFT), x, y + track.area.height - 1);
    rig.draw();
    rig.pointer(MouseEventKind::Up(LEFT), x, y + track.area.height - 1);
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    take_around(&mut rig.app, epoch).expect("a jump on letting go");
    // The thumb is back at the top, where the list stands.
    let thumb = |rig: &Rig| -> Vec<usize> {
        let glyphs = rig.glyphs();
        (0..glyphs.len())
            .filter(|row| glyphs[*row] != " ")
            .collect()
    };
    assert_eq!(thumb(&rig), [0]);
    let (_, fresh) = rig
        .history
        .land_around(List::Activity, all[..100].to_vec(), PageTail::End);
    rig.app.arrive(all[0].id, fresh);
    // The frame that draws the new place keeps the thumb where it was, and
    // the next ones move it down by the clock.
    rig.app.now = at(t0, 10);
    rig.draw();
    assert_eq!(thumb(&rig), [0]);
    // The list is off its top now, so the header folds and the list takes
    // its rows, which moves the row the thumb glides to.
    rig.app.now = at(t0, 80);
    rig.draw();
    let end = usize::try_from(rig.track().geometry.thumb().0).expect("a small number");
    assert!(end > 4, "the thumb has a way to go: {end}");
    rig.app.now = at(t0, 130);
    rig.draw();
    let half = thumb(&rig)[0];
    assert_eq!(rig.app.bars_wake(), Some(at(t0, 146)));
    // The header folds over a fixed span, so the row the thumb ends on is
    // known once both have stopped.
    rig.app.now = at(t0, 180);
    rig.draw();
    let end = usize::try_from(rig.track().geometry.thumb().0).expect("a small number");
    assert!(half > 0 && half < end, "{half} of {end}");
    // The fold ended after the glide, so the thumb glides on to its row.
    rig.app.now = at(t0, 300);
    rig.draw();
    assert_eq!(thumb(&rig), [end]);
    // The pointer is on the bar, so it is not fading either.
    assert_eq!(rig.app.bars_wake(), None);
}

#[test]
fn a_thumb_that_comes_back_to_held_entries_asks_for_nothing() {
    let mut rig = Rig::with(calls(5500..5800, 5800));
    rig.draw();
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    rig.pointer(MouseEventKind::Drag(LEFT), x, y + track.area.height - 1);
    rig.draw();
    assert!(rig.app.holds_view());
    rig.pointer(MouseEventKind::Drag(LEFT), x, y + 1);
    rig.draw();
    assert!(rig.app.holds_view());
    rig.pointer(MouseEventKind::Up(LEFT), x, y + 1);
    rig.draw();
    assert!(!rig.app.holds_view());
    assert_eq!(take_around(&mut rig.app, 0), None);
}

#[test]
fn a_session_shown_instead_drops_the_place_the_thumb_was_going_to() {
    let mut rig = Rig::with(calls(5500..5800, 5800));
    rig.draw();
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    rig.pointer(MouseEventKind::Drag(LEFT), x, y + track.area.height - 1);
    rig.draw();
    rig.pointer(MouseEventKind::Up(LEFT), x, y);
    assert!(rig.app.holds_view());
    // A tab of the session clicked.
    let under = Under {
        target: Some(Target::Tab(Tab::Prompts)),
        ..Under::default()
    };
    rig.app.on_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(LEFT),
            column: 20,
            row: 5,
            modifiers: KeyModifiers::NONE,
        },
        under,
    );
    assert!(!rig.app.holds_view());
}

#[test]
fn a_drag_just_past_the_held_entries_asks_for_a_byte_just_before_the_oldest_held_one() {
    // The newest 300 of 5,800 calls, the oldest of them at byte 550,000.
    let drag_to = |row: u16| {
        let mut rig = Rig::with(calls(5500..5800, 5800));
        rig.draw();
        let track = rig.track();
        let (x, y) = (track.area.x, track.area.y);
        rig.pointer(MouseEventKind::Down(LEFT), x, y);
        rig.pointer(MouseEventKind::Drag(LEFT), x, y + row);
        rig.draw();
        rig.pointer(MouseEventKind::Up(LEFT), x, y + row);
        rig.draw();
        let epoch = rig.history.epoch(List::Activity);
        take_around(&mut rig.app, epoch)
    };
    let mut rig = Rig::with(calls(5500..5800, 5800));
    rig.draw();
    let height = rig.track().area.height;
    // The first row of the track whose place no held entry covers.
    let (_, _, jump_at, _) = (1..height)
        .find_map(drag_to)
        .expect("a row past the held entries");
    assert!((500_000..550_000).contains(&jump_at), "{jump_at}");
}

#[test]
fn an_answer_of_entries_already_held_leaves_the_view_where_it_is() {
    let mut rig = Rig::with(calls(5500..5800, 5800));
    // The rows, less the thumb at their end.
    let text = |rig: &mut Rig| -> Vec<String> {
        rig.entries()
            .iter()
            .map(|row| row.trim_end_matches(['█', '┃', ' ']).to_owned())
            .collect()
    };
    let before = text(&mut rig);
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    rig.pointer(MouseEventKind::Drag(LEFT), x, y + track.area.height - 1);
    rig.draw();
    rig.pointer(MouseEventKind::Up(LEFT), x, y + track.area.height - 1);
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    take_around(&mut rig.app, epoch).expect("a jump on letting go");
    // The daemon's answer holds the entries around the place, which are
    // all held already.
    let held: Vec<Said> = rig.history.facts.activity[100..200].to_vec();
    let place = held[50].id;
    let (_, fresh) = rig
        .history
        .land_around(List::Activity, held, PageTail::More);
    assert_eq!(fresh, 0);
    rig.app.arrive(place, fresh);
    assert!(!rig.app.holds_view());
    assert_eq!(text(&mut rig), before);
}

#[test]
fn a_place_in_a_gap_or_among_the_older_entries_is_a_byte_between_the_entries_each_side() {
    let placed = |run: usize, start: usize, line: u64| Placed {
        index: 0,
        id: EntryId { line, index: 0 },
        open: false,
        run,
        start,
        height: 1,
    };
    // Two runs of two lines, 10 entries not held between them and 20
    // older than both.
    let held = [
        placed(0, 0, 900),
        placed(0, 1, 800),
        placed(1, 2, 300),
        placed(1, 3, 200),
    ];
    let gaps = Gaps::from([(
        EntryId {
            line: 300,
            index: 0,
        },
        10,
    )]);
    let shape = Shape {
        gaps: &gaps,
        older: 20,
    };
    // The bar's lines: the first run takes 0 and 1, the gap 2 to 11, the
    // second run 12 and 13, and the older entries 14 to 33.
    let byte = |at| seek_byte(&held, shape, (at, 4));
    // The top of the gap is the byte of the oldest entry above it.
    assert_eq!(byte(2), Some(800));
    assert_eq!(byte(7), Some(550));
    assert_eq!(byte(11), Some(350));
    // The older entries run from the oldest held one to the first byte.
    assert_eq!(byte(14), Some(200));
    assert_eq!(byte(24), Some(100));
    assert_eq!(byte(34), Some(0));
    assert_eq!(byte(500), Some(0));
    assert_eq!(seek_byte(&[], shape, (3, 0)), None);
}

#[test]
fn a_seek_lands_on_the_run_that_covers_it_and_on_none_in_a_gap() {
    let placed = |run: usize, start: usize, id: u64| Placed {
        index: 0,
        id: EntryId { line: id, index: 0 },
        open: false,
        run,
        start,
        height: 1,
    };
    // Two runs of two lines, and 10 entries not held between them.
    let held = [
        placed(0, 0, 900),
        placed(0, 1, 800),
        placed(1, 2, 300),
        placed(1, 3, 200),
    ];
    let gaps = Gaps::from([(
        EntryId {
            line: 300,
            index: 0,
        },
        10,
    )]);
    let shape = Shape {
        gaps: &gaps,
        older: 0,
    };
    let seek = |at| seek_line(&held, shape, Filtering::Unfiltered, (at, 4));
    // 4 lines held by 4 entries: each entry not held takes a line.
    assert_eq!(seek(0), Some((0, 0)));
    assert_eq!(seek(1), Some((0, 1)));
    assert_eq!(seek(2), None);
    assert_eq!(seek(11), None);
    assert_eq!(seek(12), Some((1, 2)));
    assert_eq!(seek(13), Some((1, 3)));
    assert_eq!(seek(14), None);
    // A filter counts none that are not held.
    assert_eq!(
        seek_line(&held, shape, Filtering::Filtered, (2, 4)),
        Some((1, 2))
    );
}
