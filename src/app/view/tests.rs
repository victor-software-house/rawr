use std::path::Path;
use std::time::Instant;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{
    KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

use super::*;
use crate::app::facts::Way;
use crate::app::history::Ask;
use crate::app::state::Action;
use crate::app::state::fixtures::{agent, pane};
use crate::catalog::Hit;

const OWN: &str = "block-own";

/// The transcript of every session the fixtures make.
const TRANSCRIPT: &str = "/work/shop/session.jsonl";

/// The text of `app` drawn on a 100 by 40 screen, one line a row.
fn screen(app: &mut App) -> String {
    let agent = app.current().cloned();
    let shown = agent.as_ref().map(|agent| (agent, None));
    let mut terminal = Terminal::new(TestBackend::new(100, 40)).expect("a test terminal");
    terminal
        .draw(|frame| {
            draw(frame, app, shown);
        })
        .expect("the app draws");
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn panes() -> Vec<Pane> {
    vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        pane(OWN, "work/shell", Status::Stopped, &["Fix checkout"]),
        pane("block-b", "beta/two", Status::Idle, &["Tune search"]),
    ]
}

#[test]
fn a_stand_in_draws_its_own_pane_and_no_search() {
    let mut app = App::stand_in(OWN.to_owned());
    app.set_panes(panes());
    for arrangement in [Arrangement::Rails, Arrangement::Single] {
        app.arrangement = arrangement;
        let text = screen(&mut app);
        for shown in ["Fix checkout", "work/shell"] {
            assert!(
                text.contains(shown),
                "{arrangement:?} lacks {shown}: {text}"
            );
        }
        for hidden in [
            "alpha/one",
            "beta/two",
            "Fix login",
            "Tune search",
            "Panes",
            "ctrl+f",
        ] {
            assert!(
                !text.contains(hidden),
                "{arrangement:?} draws {hidden}: {text}"
            );
        }
    }
}

#[test]
fn an_opened_pane_draws_under_opened_with_a_close_mark_and_resumes_only() {
    let mut app = App::new(None);
    app.cols = 100;
    app.set_panes(panes());
    let before = screen(&mut app);
    assert!(before.contains("Go to pane"), "{before}");
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    app.set_results(vec![Hit {
        agent: agent("old-0", "Old work"),
        snippet: None,
        prompts: 1,
    }]);
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    let session = screen(&mut app);
    assert!(session.contains("Resume"), "{session}");
    assert!(!session.contains("Go to pane"), "{session}");
    app.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    // The move of focus is done.
    app.moved = None;
    let list = screen(&mut app);
    assert!(list.contains("Opened"), "{list}");
    let rows: Vec<&str> = list.lines().collect();
    let header = rows
        .iter()
        .position(|row| row.contains("Opened"))
        .expect("an Opened header");
    let first = rows
        .iter()
        .position(|row| row.contains("Fix login"))
        .expect("the first pane");
    assert!(header < first, "{list}");
    assert!(
        rows.iter()
            .any(|row| row.contains("Old work") && row.contains('×')),
        "{list}"
    );
}

#[test]
fn the_full_app_points_to_the_search() {
    let mut app = App::new(None);
    app.set_panes(panes());
    assert!(screen(&mut app).contains("ctrl+f search every session"));
}

/// A session's activity of `count` calls, oldest first, shown on a screen
/// the tests resize.
struct Rig {
    app: App,
    history: History,
    /// Where the last frame left the view.
    reach: Option<Reach>,
    /// Where the last frame put what takes a click.
    hits: Hits,
    terminal: Terminal<TestBackend>,
}

/// The tool call number `place`, one line folded.
fn call(place: usize, text: &str) -> Said {
    Said {
        id: EntryId {
            line: u64::try_from(place).expect("a small number") * 100,
            index: 0,
        },
        at: None,
        text: text.to_owned(),
        role: EntryRole::Tool {
            name: "Read".to_owned(),
        },
        more: None,
        call: None,
        result: None,
    }
}

/// The facts of a transcript read whole, which keep the calls `places`
/// among `total`.
fn calls(places: Range<usize>, total: usize) -> Facts {
    Facts {
        activity: places
            .map(|place| call(place, &format!("file-{place}.rs")))
            .collect(),
        activity_total: total,
        whole: true,
        ..Facts::default()
    }
}

impl Rig {
    fn new(count: usize) -> Self {
        Self::with(calls(0..count, count))
    }

    fn with(facts: Facts) -> Self {
        let mut app = App::new(None);
        app.set_panes(vec![pane(
            "block-a",
            "alpha/one",
            Status::Idle,
            &["Fix login"],
        )]);
        app.tab = Tab::Activity;
        app.cols = 120;
        let mut history = History::default();
        history.merge(facts);
        Self {
            app,
            history,
            reach: None,
            hits: Hits::default(),
            terminal: Terminal::new(TestBackend::new(120, 40)).expect("a test terminal"),
        }
    }

    /// Draws a frame, as the loop does, and returns what it shows.
    fn draw(&mut self) -> Vec<String> {
        self.frame();
        let buffer = self.terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    /// Draws a frame and keeps where it scrolled to.
    fn frame(&mut self) {
        let agent = self.app.current().cloned();
        let shown = agent.as_ref().map(|agent| (agent, Some(&self.history)));
        let mut hits = None;
        self.terminal
            .draw(|frame| hits = Some(draw(frame, &mut self.app, shown)))
            .expect("the app draws");
        let hits = hits.expect("a frame was drawn");
        self.app.settle(&hits.tops, hits.anchor, &hits.bars);
        self.app.cols = hits.width;
        self.reach = hits.reach;
        self.app.found_seek(hits.seek);
        self.hits = hits;
    }

    /// The entries a frame shows, one text each.
    fn entries(&mut self) -> Vec<String> {
        self.draw()
            .into_iter()
            .filter(|line| line.contains("Read("))
            .map(|line| line.trim().to_owned())
            .collect()
    }

    /// How many entries have been laid out.
    fn laid(&self) -> usize {
        self.app.layouts.laid()
    }

    fn scroll(&mut self, lines: i64) {
        self.app.scroll_lines(Focus::Session, lines);
    }
}

#[test]
fn a_tab_counts_the_whole_session_once_it_is_read() {
    let mut rig = Rig::new(300);
    rig.history.facts.activity_total = 2400;
    let rows = rig.draw();
    assert!(
        rows.iter().any(|row| row.contains("Activity 2400 ")),
        "{rows:?}"
    );
    // The newest 300 are read and the start is not.
    let mut partial = calls(0..300, 300);
    partial.whole = false;
    rig.history = History::default();
    rig.history.merge(partial);
    let rows = rig.draw();
    assert!(
        rows.iter().any(|row| row.contains("Activity 300+ ")),
        "{rows:?}"
    );
}

/// The rows drawn after the daemon sends `read`, as the window merges it.
fn after_read(rig: &mut Rig, read: Facts) -> Vec<String> {
    rig.history.merge(read);
    rig.draw()
}

#[test]
fn a_read_of_the_newest_part_after_a_whole_one_keeps_the_whole_counts() {
    let mut rig = Rig::with(calls(0..300, 2400));
    let mut partial = calls(0..300, 785);
    partial.whole = false;
    let rows = after_read(&mut rig, partial);
    assert!(
        rows.iter().any(|row| row.contains("Activity 2400 ")),
        "{rows:?}"
    );
    assert!(
        !rows.iter().any(|row| row.contains("reading older lines")),
        "{rows:?}"
    );
}

#[test]
fn a_rewrite_shows_the_part_read_with_a_plus_again() {
    let mut rig = Rig::with(calls(0..300, 2400));
    // The transcript was written again: its newest entries number lower.
    let mut partial = calls(0..100, 100);
    partial.whole = false;
    let rows = after_read(&mut rig, partial);
    assert!(
        rows.iter().any(|row| row.contains("Activity 100+ ")),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|row| row.contains("reading older lines")),
        "{rows:?}"
    );
}

/// What the daemon answers to the older page `ask`, from calls `places`.
fn older_page(places: Range<usize>, texts: impl Fn(usize) -> String) -> Vec<Said> {
    places.map(|place| call(place, &texts(place))).collect()
}

#[test]
fn the_view_waits_at_the_oldest_held_entry_for_its_page() {
    let mut rig = Rig::with(calls(1000..1300, 2400));
    rig.scroll(100_000);
    let shown = rig.entries();
    // The oldest held entry is the last row, with nothing drawn below it.
    assert!(
        shown.last().expect("rows").contains("file-1000.rs"),
        "{shown:?}"
    );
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
    rig.history.land(ask, page, true);
    rig.scroll(100_000);
    let shown = rig.entries();
    assert!(
        shown.last().expect("rows").contains("file-900.rs"),
        "{shown:?}"
    );
}

#[test]
fn the_view_does_not_draw_across_a_gap() {
    let mut rig = Rig::with(calls(1000..1300, 5000));
    // The facts of the newest 300 come, with the entries between not held.
    rig.history.merge(calls(4700..5000, 5000));
    assert_eq!(rig.history.shape(List::Activity).gaps.len(), 1);
    rig.scroll(100_000);
    let shown = rig.entries();
    assert!(
        shown.last().expect("rows").contains("file-4700.rs"),
        "{shown:?}"
    );
    assert!(shown.iter().all(|row| !row.contains("file-1299.rs")));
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
    rig.app.filters[Focus::Session.index()] = "cargo".to_owned();
    let shown = rig.entries();
    assert!(
        shown.iter().all(|row| row.contains("cargo test")),
        "{shown:?}"
    );
    assert!(shown.len() > 5);
    rig.scroll(100_000);
    let shown = rig.entries();
    assert!(
        shown.last().expect("rows").contains("cargo test 1000"),
        "{shown:?}"
    );
    let reach = rig.reach.expect("the view shows entries");
    let ask = rig.history.settle(reach, 200).expect("a page is asked for");
    assert_eq!(ask.way, Way::Older);
    // Older matches appear as the reader scrolls on.
    rig.history.land(ask, older_page(900..1000, text), true);
    rig.scroll(100_000);
    let shown = rig.entries();
    assert!(
        shown.last().expect("rows").contains("cargo test 900"),
        "{shown:?}"
    );
}

/// Draws a frame and answers the page the view asks for from `all`, as the
/// daemon does. Whether it asked for one.
fn load_older(rig: &mut Rig, all: &[Said]) -> bool {
    rig.frame();
    let Some(reach) = rig.reach else {
        return false;
    };
    let Some(ask) = rig.history.settle(reach, 200) else {
        return false;
    };
    let end = all.partition_point(|said| said.id < ask.at);
    let from = end.saturating_sub(ask.count);
    rig.history.land(ask, all[from..end].to_vec(), from > 0);
    true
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
    rig.app.filters[Focus::Session.index()] = "nothing".to_owned();
    let mut pages = 0;
    while load_older(&mut rig, &all) {
        pages += 1;
        assert!(rig.history.facts.activity.len() <= 3000);
        assert!(pages < 100, "pages keep coming");
    }
    // 2,700 entries more than the newest 300, a page of 100 at a time.
    assert_eq!(pages, 27);
    let rows = rig.draw();
    assert!(
        rows.iter().any(|row| row.contains("Nothing matches")),
        "{rows:?}"
    );
    assert!(
        rows.iter()
            .any(|row| row.contains("ctrl+f searches the whole session")),
        "{rows:?}"
    );
}

#[test]
fn a_filter_whose_matches_are_the_newest_stops_at_the_bound() {
    let all: Vec<Said> = (0..5000)
        .map(|place| call(place, &format!("file-{place}.rs")))
        .collect();
    let mut rig = Rig::with(calls(4700..5000, 5000));
    // The calls 4900 to 4999 match, and nothing older that is held.
    rig.app.filters[Focus::Session.index()] = "file-49".to_owned();
    let mut pages = 0;
    while load_older(&mut rig, &all) {
        pages += 1;
        assert!(rig.history.facts.activity.len() <= 3000);
        assert!(pages < 100, "pages keep coming");
    }
    assert_eq!(pages, 27);
    assert_eq!(rig.history.facts.activity.len(), 3000);
    rig.scroll(100_000);
    let rows = rig.draw();
    assert!(
        rows.iter()
            .any(|row| row.contains("ctrl+f searches the whole session")),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|row| row.contains("file-4900.rs")),
        "{rows:?}"
    );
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
        said(&rig.app, layouts, None, source, 100, 20).bar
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
    rig.history.land(ask, page, true);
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
        kind: MouseEventEntryRole::Down(MouseButton::Left),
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
    assert!(shown[0].contains("file-257.rs"), "{shown:?}");
    assert_eq!(busy.entries(), shown);
}

#[test]
fn a_view_whose_entry_is_gone_stays_at_the_nearest_newer_one() {
    let mut rig = Rig::new(300);
    rig.scroll(42);
    let shown = rig.entries();
    assert!(shown[0].contains("file-257.rs"), "{shown:?}");
    // The entry the view is anchored in goes, as when the daemon's facts
    // keep fewer of the older entries, or a filter hides it.
    rig.history.facts.activity.remove(257);
    let shown = rig.entries();
    assert!(shown[0].contains("file-258.rs"), "{shown:?}");
}

#[test]
fn a_wheel_step_counts_when_the_anchor_entry_is_gone() {
    let mut rig = Rig::new(300);
    rig.scroll(42);
    let shown = rig.entries();
    assert!(shown[0].contains("file-257.rs"), "{shown:?}");
    // The entry goes in the frame the wheel steps 2 lines: the view stays
    // at the nearest newer entry, 41 lines down, and then moves the 2.
    rig.history.facts.activity.remove(257);
    rig.scroll(2);
    let shown = rig.entries();
    assert!(shown[0].contains("file-255.rs"), "{shown:?}");
}

#[test]
fn an_unscrolled_list_follows_the_newest_entry() {
    let mut rig = Rig::new(300);
    assert!(rig.entries()[0].contains("file-299.rs"));
    rig.history.facts.activity.push(call(300, "file-new.rs"));
    assert!(rig.entries()[0].contains("file-new.rs"));
}

impl Rig {
    /// The pages the loop would ask for after the last frame: none while
    /// the view is held for a thumb.
    fn asks(&mut self) -> Vec<Ask> {
        if self.app.holds_view() {
            return Vec::new();
        }
        let reach = self.reach;
        reach
            .and_then(|reach| self.history.settle(reach, 200))
            .into_iter()
            .collect()
    }

    /// The pointer's report `kind` at `column`, `row`, over what the last
    /// frame drew there.
    fn pointer(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        let under = self.hits.under(column, row);
        self.app.on_mouse(
            MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
            under,
        );
    }

    /// The session list's scrollbar as the last frame drew it.
    fn track(&self) -> Track {
        self.hits
            .bars
            .iter()
            .find(|track| track.list == Focus::Session)
            .copied()
            .expect("the list does not fit, so a bar is drawn")
    }

    /// The glyph in each row of the scrollbar's column in the last frame.
    fn glyphs(&self) -> Vec<String> {
        let track = self.track();
        let buffer = self.terminal.backend().buffer();
        (track.area.y..track.area.bottom())
            .map(|y| buffer[(track.area.x, y)].symbol().to_owned())
            .collect()
    }
}

const LEFT: MouseButton = MouseButton::Left;

fn at(start: Instant, ms: u64) -> Instant {
    start + Duration::from_millis(ms)
}

/// The rows of `glyphs` that hold `glyph`.
fn rows_of(glyphs: &[String], glyph: &str) -> Vec<usize> {
    (0..glyphs.len())
        .filter(|row| glyphs[*row] == glyph)
        .collect()
}

#[test]
fn dragging_the_thumb_five_rows_down_moves_it_and_the_list_with_it() {
    let mut rig = Rig::new(300);
    rig.draw();
    let track = rig.track();
    let (top, size) = track.geometry.thumb();
    assert_eq!(top, 0);
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    rig.pointer(MouseEventEntryRole::Drag(LEFT), x, y + 5);
    let shown = rig.entries();
    let size = usize::try_from(size).expect("a small number");
    assert_eq!(
        rows_of(&rig.glyphs(), "█"),
        (5..5 + size).collect::<Vec<_>>()
    );
    assert_eq!(rig.track().geometry.thumb().0, 5);
    let offset = usize::try_from(track.geometry.offset_for_top(5)).expect("a small number");
    assert!(
        shown[0].contains(&format!("file-{}.rs", 299 - offset)),
        "{shown:?}"
    );
}

#[test]
fn a_drag_goes_on_when_the_pointer_leaves_the_bar_column() {
    let mut rig = Rig::new(300);
    rig.draw();
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    rig.pointer(MouseEventEntryRole::Drag(LEFT), x - 30, y + 5);
    rig.draw();
    assert_eq!(rig.track().geometry.thumb().0, 5);
    rig.pointer(MouseEventEntryRole::Up(LEFT), x - 30, y + 5);
    assert_eq!(rig.app.held_thumb(Focus::Session), None);
}

#[test]
fn a_press_on_the_track_below_the_thumb_pages_down_by_the_lists_height() {
    let mut rig = Rig::new(300);
    rig.draw();
    let track = rig.track();
    let height = usize::from(track.area.height);
    rig.pointer(
        MouseEventEntryRole::Down(LEFT),
        track.area.x,
        track.area.bottom() - 1,
    );
    let shown = rig.entries();
    assert!(
        shown[0].contains(&format!("file-{}.rs", 299 - height)),
        "{shown:?}"
    );
    // The wheel reports read before the press are stale.
    assert_eq!(rig.app.take_cleared(), [Focus::Session]);
    // A press above the thumb pages back to the top.
    let thumb = rig.track().geometry.thumb().0;
    assert!(thumb > 0);
    rig.pointer(MouseEventEntryRole::Down(LEFT), track.area.x, track.area.y);
    assert!(rig.entries()[0].contains("file-299.rs"));
}

#[test]
fn a_bar_is_drawn_only_when_the_list_does_not_fit() {
    let mut rig = Rig::new(5);
    rig.draw();
    assert_eq!(rig.hits.bars.len(), 0);
    let mut rig = Rig::new(300);
    rig.draw();
    assert_eq!(rig.hits.bars.len(), 1);
}

#[test]
fn the_bar_column_takes_a_press_before_the_column_it_is_in() {
    let mut rig = Rig::new(300);
    rig.draw();
    let track = rig.track();
    for y in track.area.y..track.area.bottom() {
        assert_eq!(
            rig.hits.target(track.area.x, y),
            Some(Target::Bar(Focus::Session)),
            "row {y}"
        );
    }
}

#[test]
fn the_bar_shows_while_the_list_scrolls_and_is_gone_a_second_after() {
    let mut rig = Rig::new(300);
    let base = Instant::now();
    let t0 = at(base, 1000);
    rig.app.now = base;
    rig.draw();
    assert!(rig.glyphs().iter().all(|glyph| glyph == " "));
    // The list leaves its top and the header folds, a second before the
    // scroll that the bar's clock starts from.
    rig.scroll(10);
    rig.draw();
    rig.app.now = t0;
    rig.scroll(0);
    let mut seen = Vec::new();
    let mut first_rows: Option<Vec<String>> = None;
    for ms in [0, 799, 800, 899, 999, 1000, 1500] {
        rig.app.now = at(t0, ms);
        let rows = rig.draw();
        let track = rig.track();
        let top = u16::try_from(track.geometry.thumb().0).expect("a small number");
        let cell = &rig.terminal.backend().buffer()[(track.area.x, track.area.y + top)];
        // A blank cell has no colour of its own to compare.
        let ink = (cell.symbol() != " ").then(|| cell.style().fg).flatten();
        seen.push((cell.symbol().to_owned(), ink));
        // The text keeps its columns whether the bar shows or not.
        let column = usize::from(track.area.x);
        let first = first_rows.get_or_insert_with(|| rows.clone());
        assert!(
            rows.iter()
                .zip(first.iter())
                .all(|(now, then)| now.chars().take(column).eq(then.chars().take(column))),
            "at {ms} ms the text moved"
        );
    }
    let want =
        |glyph: &str, style: Option<Style>| (glyph.to_owned(), style.and_then(|style| style.fg));
    assert_eq!(
        seen,
        [
            want("┃", Some(theme::line())),
            want("┃", Some(theme::line())),
            want("┃", Some(theme::fading(1))),
            want("┃", Some(theme::fading(2))),
            want("┃", Some(theme::fading(4))),
            want(" ", None),
            want(" ", None),
        ]
    );
}

#[test]
fn hovering_the_last_column_shows_the_bar_with_the_thumb_a_full_cell() {
    let mut rig = Rig::new(300);
    let t0 = Instant::now();
    rig.app.now = t0;
    rig.draw();
    let track = rig.track();
    assert!(rig.glyphs().iter().all(|glyph| glyph == " "));
    rig.pointer(
        MouseEventEntryRole::Moved,
        track.area.x,
        track.area.bottom() - 1,
    );
    rig.draw();
    let (top, size) = track.geometry.thumb();
    let (top, size) = (
        usize::try_from(top).expect("a small number"),
        usize::try_from(size).expect("a small number"),
    );
    assert_eq!(
        rows_of(&rig.glyphs(), "█"),
        (top..top + size).collect::<Vec<_>>()
    );
    // The pointer going off it leaves the thumb a line again, for a while.
    rig.app.now = at(t0, 50);
    rig.pointer(MouseEventEntryRole::Moved, 10, 10);
    rig.draw();
    assert_eq!(
        rows_of(&rig.glyphs(), "┃"),
        (top..top + size).collect::<Vec<_>>()
    );
    rig.app.now = at(t0, 1100);
    rig.draw();
    assert!(rig.glyphs().iter().all(|glyph| glyph == " "));
}

#[test]
fn a_drag_past_the_held_entries_keeps_the_view_where_it_was() {
    // The newest 300 of 5,800 calls.
    let mut rig = Rig::with(calls(5500..5800, 5800));
    rig.draw();
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    // One row down stands for a place among the 300 held.
    rig.pointer(MouseEventEntryRole::Drag(LEFT), x, y + 1);
    // The rows, less the thumb at their end.
    let text = |rig: &mut Rig| -> Vec<String> {
        rig.entries()
            .iter()
            .map(|row| row.trim_end_matches(['█', '┃', ' ']).to_owned())
            .collect()
    };
    let held = text(&mut rig);
    assert!(!held[0].contains("file-5799.rs"), "{held:?}");
    for row in 2..track.area.height {
        rig.pointer(MouseEventEntryRole::Drag(LEFT), x, y + row);
        assert_eq!(text(&mut rig), held, "row {row}");
    }
    // The thumb is at the bottom of the track all the same.
    assert_eq!(rig.glyphs().last().map(String::as_str), Some("█"));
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
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    let mut sent = Vec::new();
    for row in 1..track.area.height {
        rig.pointer(MouseEventEntryRole::Drag(LEFT), x, y + row);
        rig.draw();
        asked.extend(rig.asks());
        sent.extend(rig.app.take_jump(|_, _| epoch));
    }
    rig.pointer(MouseEventEntryRole::Up(LEFT), x, y + track.area.height - 1);
    rig.draw();
    asked.extend(rig.asks());
    sent.extend(rig.app.take_jump(|_, _| epoch));
    // The first place no held entry covers is asked for at once, and the
    // places the thumb passes on its way wait for the answer.
    assert_eq!(sent.len(), 1, "{sent:?}");
    let first = &sent[0];
    assert_eq!(
        (first.list, first.ask, first.path.as_path()),
        (List::Activity, 1, Path::new(TRANSCRIPT))
    );
    assert!((500_000..550_000).contains(&first.at), "{}", first.at);
    assert_eq!(asked, [], "no page is asked for on the way");
    let path = Path::new(TRANSCRIPT);
    assert!(rig.app.expects(path, List::Activity, first.ask, epoch));
    assert!(!rig.app.expects(path, List::Activity, first.ask + 1, epoch));
    // The first answer lands, and the view shows its place.
    let near = usize::try_from(first.at / 100).expect("a small number");
    let (_, fresh) =
        rig.history
            .land_around(List::Activity, all[near - 50..near + 50].to_vec(), true);
    rig.app.arrive(all[near].id, fresh);
    let shown = rig.entries();
    assert!(shown[0].contains(&format!("file-{near}.rs")), "{shown:?}");
    // The thumb stood on the bottom of the track all the while: its place
    // is found and asked for next, the newest, the start of the transcript.
    rig.draw();
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    let last = rig
        .app
        .take_jump(|_, _| epoch)
        .expect("a jump to the newest place");
    assert_eq!(last.ask, 2);
    assert!(last.at < 20_000, "{}", last.at);
    assert_eq!(rig.app.take_jump(|_, _| epoch), None);
    // Its answer: the first 100 calls, and the start of the transcript
    // among them.
    let (_, fresh) = rig
        .history
        .land_around(List::Activity, all[..100].to_vec(), false);
    rig.app.arrive(all[0].id, fresh);
    let shown = rig.entries();
    assert!(
        shown.last().is_some_and(|row| row.contains("file-0.rs")),
        "{shown:?}"
    );
    assert!(shown.iter().all(|row| !row.contains("file-5799.rs")));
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
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    let mut sent = Vec::new();
    for row in [3, 8, 14] {
        rig.pointer(MouseEventEntryRole::Drag(LEFT), x, y + row);
        rig.draw();
        sent.extend(rig.app.take_jump(|_, _| epoch));
        // Never more than one is in flight.
        assert_eq!(rig.app.take_jump(|_, _| epoch), None, "row {row}");
    }
    assert_eq!(sent.len(), 1, "{sent:?}");
    let first = sent.remove(0);
    // The first answer lands while the thumb is held at the third place.
    let near = usize::try_from(first.at / 100).expect("a small number");
    let (_, fresh) =
        rig.history
            .land_around(List::Activity, all[near - 50..near + 50].to_vec(), true);
    rig.app.arrive(all[near].id, fresh);
    rig.draw();
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    let newest = rig
        .app
        .take_jump(|_, _| epoch)
        .expect("a jump to the newest place");
    assert_eq!(newest.ask, first.ask + 1);
    assert!(newest.at < first.at, "{} {}", newest.at, first.at);
    assert_eq!(rig.app.take_jump(|_, _| epoch), None);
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
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    rig.pointer(
        MouseEventEntryRole::Drag(LEFT),
        x,
        y + track.area.height - 1,
    );
    rig.draw();
    rig.pointer(MouseEventEntryRole::Up(LEFT), x, y + track.area.height - 1);
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    rig.app
        .take_jump(|_, _| epoch)
        .expect("a jump on letting go");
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
        .land_around(List::Activity, all[..100].to_vec(), false);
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
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    rig.pointer(
        MouseEventEntryRole::Drag(LEFT),
        x,
        y + track.area.height - 1,
    );
    rig.draw();
    assert!(rig.app.holds_view());
    rig.pointer(MouseEventEntryRole::Drag(LEFT), x, y + 1);
    rig.draw();
    assert!(rig.app.holds_view());
    rig.pointer(MouseEventEntryRole::Up(LEFT), x, y + 1);
    rig.draw();
    assert!(!rig.app.holds_view());
    assert_eq!(rig.app.take_jump(|_, _| 0), None);
}

#[test]
fn a_session_shown_instead_drops_the_place_the_thumb_was_going_to() {
    let mut rig = Rig::with(calls(5500..5800, 5800));
    rig.draw();
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    rig.pointer(
        MouseEventEntryRole::Drag(LEFT),
        x,
        y + track.area.height - 1,
    );
    rig.draw();
    rig.pointer(MouseEventEntryRole::Up(LEFT), x, y);
    assert!(rig.app.holds_view());
    // A tab of the session clicked.
    let under = Under {
        target: Some(Target::Tab(Tab::Prompts)),
        ..Under::default()
    };
    rig.app.on_mouse(
        MouseEvent {
            kind: MouseEventEntryRole::Down(LEFT),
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
        rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
        rig.pointer(MouseEventEntryRole::Drag(LEFT), x, y + row);
        rig.draw();
        rig.pointer(MouseEventEntryRole::Up(LEFT), x, y + row);
        rig.draw();
        let epoch = rig.history.epoch(List::Activity);
        rig.app.take_jump(|_, _| epoch)
    };
    let mut rig = Rig::with(calls(5500..5800, 5800));
    rig.draw();
    let height = rig.track().area.height;
    // The first row of the track whose place no held entry covers.
    let jump = (1..height)
        .find_map(drag_to)
        .expect("a row past the held entries");
    assert!((500_000..550_000).contains(&jump.at), "{}", jump.at);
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
    rig.pointer(MouseEventEntryRole::Down(LEFT), x, y);
    rig.pointer(
        MouseEventEntryRole::Drag(LEFT),
        x,
        y + track.area.height - 1,
    );
    rig.draw();
    rig.pointer(MouseEventEntryRole::Up(LEFT), x, y + track.area.height - 1);
    rig.draw();
    let epoch = rig.history.epoch(List::Activity);
    rig.app
        .take_jump(|_, _| epoch)
        .expect("a jump on letting go");
    // The daemon's answer holds the entries around the place, which are
    // all held already.
    let held: Vec<Said> = rig.history.facts.activity[100..200].to_vec();
    let place = held[50].id;
    let (_, fresh) = rig.history.land_around(List::Activity, held, true);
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
    let seek = |at| seek_line(&held, shape, false, (at, 4));
    // 4 lines held by 4 entries: each entry not held takes a line.
    assert_eq!(seek(0), Some((0, 0)));
    assert_eq!(seek(1), Some((0, 1)));
    assert_eq!(seek(2), None);
    assert_eq!(seek(11), None);
    assert_eq!(seek(12), Some((1, 2)));
    assert_eq!(seek(13), Some((1, 3)));
    assert_eq!(seek(14), None);
    // A filter counts none that are not held.
    assert_eq!(seek_line(&held, shape, true, (2, 4)), Some((1, 2)));
}

/// The time of the frame at the 99th percentile of `times`.
fn p99(times: &mut [Duration]) -> Duration {
    times.sort();
    times[times.len() * 99 / 100]
}

/// Frame times with 3,000 entries held, at 120 columns, in a release build:
/// `cargo test --release -- --ignored frame_time --nocapture`. A frame that
/// scrolls and a frame after the width changed, which lays every entry out
/// again.
#[test]
#[ignore = "a timing run, in a release build"]
fn frame_time_with_three_thousand_entries() {
    let mut rig = Rig::new(3000);
    // Some entries open to a longer text, and some have a result.
    for (place, call) in rig.history.facts.activity.iter_mut().enumerate() {
        if place % 3 == 0 {
            call.more = Some(indoc::formatdoc! {"
                # Step {place}

                Read the file, then change the total
                and the tax code in it.

                - first
                - second"});
        }
        if place % 5 == 0 {
            call.result = Some(Outcome {
                text: indoc::formatdoc! {"
                    line one of {place}
                    line two
                    line three"},
                error: place % 10 == 0,
            });
        }
    }
    rig.frame();
    let mut scrolling = Vec::new();
    for step in 0..2000 {
        rig.scroll(if step % 800 < 400 { 2 } else { -2 });
        rig.app.hover = Some(Target::Entry(rig.history.facts.activity[step % 3000].id));
        let began = Instant::now();
        rig.frame();
        scrolling.push(began.elapsed());
    }
    let mut resized = Vec::new();
    for step in 0..40_u16 {
        let wide = if step % 2 == 0 { 90 } else { 120 };
        rig.terminal.backend_mut().resize(wide, 40);
        rig.app.cols = wide;
        let began = Instant::now();
        rig.frame();
        resized.push(began.elapsed());
    }
    assert_eq!(
        rig.laid(),
        3000 * 41,
        "each width change lays out every entry"
    );
    let first = resized[0];
    let (scroll, resize) = (p99(&mut scrolling), p99(&mut resized));
    eprintln!(
        "scrolling: p99 {scroll:?}, max {:?}; after a width change: first {first:?}, p99 {resize:?}, max {:?}",
        scrolling.last().expect("frames"),
        resized.last().expect("frames"),
    );
    assert!(scroll < Duration::from_millis(2), "p99 {scroll:?}");
}

/// The call each row of `entries` shows.
fn called(entries: &[String]) -> Vec<&str> {
    entries
        .iter()
        .filter_map(|row| {
            row.split_whitespace()
                .find(|word| word.starts_with("Read("))
        })
        .collect()
}

/// The row the tabs are in, as the last frame drew it.
fn header_rows_of(rows: &[String]) -> usize {
    rows.iter()
        .position(|row| row.contains("Activity"))
        .expect("the tabs are drawn")
}

#[test]
fn scrolling_the_activity_tab_folds_the_header_and_the_list_gains_eight_rows() {
    let mut rig = Rig::new(300);
    let unfolded = rig.entries();
    let tabs_unfolded = header_rows_of(&rig.draw());
    rig.scroll(10);
    rig.draw();
    // The anchor entry stays on the top row as the header folds.
    let first = rig.entries()[0].clone();
    assert!(first.contains("file-289.rs"), "{first}");
    rig.app.now += Duration::from_millis(30);
    assert!(rig.entries()[0].contains("file-289.rs"));
    rig.app.now += Duration::from_secs(1);
    let folded = rig.entries();
    assert!(folded[0].contains("file-289.rs"), "{:?}", folded[0]);
    assert_eq!(folded.len(), unfolded.len() + 8);
    let rows = rig.draw();
    assert_eq!(header_rows_of(&rows), 4, "{rows:?}");
    assert!(tabs_unfolded > 8, "{tabs_unfolded}");
    // One row holds the status, the pane's name and the session's title.
    let stub = &rows[3];
    for part in ["alpha/one", "Fix login"] {
        assert!(stub.contains(part), "{stub}");
    }
}

#[test]
fn back_at_the_top_the_header_returns_and_the_list_keeps_its_first_entry() {
    let mut rig = Rig::new(300);
    let unfolded = rig.entries();
    rig.scroll(10);
    rig.draw();
    rig.app.now += Duration::from_secs(1);
    assert_eq!(rig.entries().len(), unfolded.len() + 8);
    rig.scroll(-1000);
    rig.draw();
    rig.app.now += Duration::from_secs(1);
    let back = rig.entries();
    assert_eq!(called(&back), called(&unfolded));
    assert!(back[0].contains("file-299.rs"), "{:?}", back[0]);
    assert!(rig.draw().iter().any(|row| row.contains("Resume")));
}

#[test]
fn the_pointer_on_the_folded_header_draws_it_out_over_the_list_and_it_takes_a_click() {
    let mut rig = Rig::new(300);
    rig.scroll(10);
    rig.draw();
    rig.app.now += Duration::from_secs(1);
    let folded = rig.draw();
    assert!(
        !folded.iter().any(|row| row.contains("Resume")),
        "{folded:?}"
    );
    // The pointer moves onto the folded row.
    let row = rig.hits.folded.expect("the header is folded");
    rig.pointer(MouseEventEntryRole::Moved, row.x + 3, row.y);
    assert!(rig.app.peeked().is_some());
    rig.app.now += Duration::from_secs(1);
    let out = rig.draw();
    let at = out
        .iter()
        .position(|row| row.contains("Resume"))
        .expect("the header is drawn out");
    // The list's rows stay where they were, below the header and left of
    // the scrollbar, which fades by the clock.
    let text = |rows: &[String]| -> Vec<String> {
        rows[at + 8..37]
            .iter()
            .map(|row| row.chars().take(110).collect())
            .collect()
    };
    assert_eq!(text(&out), text(&folded));
    // The Resume button takes a click.
    let column = out[at]
        .split("Resume")
        .next()
        .expect("a row")
        .chars()
        .count();
    let (column, row) = (
        u16::try_from(column).expect("a small number"),
        u16::try_from(at).expect("a small number"),
    );
    let under = rig.hits.under(column, row);
    assert_eq!(under.target, Some(Target::Button(Button::Resume)));
    let action = rig.app.on_mouse(
        MouseEvent {
            kind: MouseEventEntryRole::Down(LEFT),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        under,
    );
    assert!(matches!(action, Action::Resume(_)), "{action:?}");
    // Off the header and the folded row, it slides back.
    rig.pointer(MouseEventEntryRole::Moved, 100, 30);
    rig.app.now += Duration::from_secs(1);
    assert_eq!(rig.app.peeked(), None);
    assert!(!rig.draw().iter().any(|row| row.contains("Resume")));
}

#[test]
fn a_list_that_fits_only_once_folded_keeps_the_header_folded() {
    // Twenty-eight calls overflow the unfolded room and fit the folded one.
    let mut rig = Rig::new(28);
    rig.scroll(2);
    rig.draw();
    for _ in 0..4 {
        rig.app.now += Duration::from_secs(1);
        rig.draw();
    }
    let rows = rig.draw();
    assert_eq!(header_rows_of(&rows), 4, "{rows:?}");
    assert_eq!(rig.entries().len(), 28);
}
