use std::path::Path;

use ratatui::layout::Rect;

use super::fixtures::{agent, pane};
use super::*;
use crate::scrollbar::{self, Shade};

const OWN: &str = "block-own";

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn three_panes(own_titles: &[&str]) -> Vec<Pane> {
    vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        pane(OWN, "work/shell", Status::Stopped, own_titles),
        pane("block-b", "beta/two", Status::Idle, &["Tune search"]),
    ]
}

fn stand_in(own_titles: &[&str]) -> App {
    let mut app = App::stand_in(OWN.to_owned());
    app.set_panes(three_panes(own_titles));
    app
}

/// A search for which the sessions `ids` are the results, as the daemon
/// answers it.
fn search_finds(app: &mut App, ids: &[&str]) {
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    app.set_results(
        ids.iter()
            .map(|id| Hit {
                agent: agent(id, "Found session"),
                snippet: None,
                prompts: 1,
            })
            .collect(),
    );
}

/// A press of the left button on `target`.
fn press_on(app: &mut App, target: Target) -> Action {
    app.on_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 3,
            row: 3,
            modifiers: KeyModifiers::NONE,
        },
        Under {
            target: Some(target),
            ..Under::default()
        },
    )
}

/// An app with the three panes, the last of which lists two sessions.
fn listed_app() -> App {
    let mut app = App::new(None);
    app.set_panes(vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        pane(OWN, "work/shell", Status::Stopped, &["Fix checkout"]),
        pane(
            "block-b",
            "beta/two",
            Status::Idle,
            &["Tune search", "Add coupons"],
        ),
    ]);
    app
}

fn selected_block(app: &App) -> &str {
    app.selected().map_or("", |pane| pane.block_id.as_str())
}

#[test]
fn enter_on_a_result_a_pane_lists_selects_its_pane_and_session() {
    let mut app = listed_app();
    search_finds(&mut app, &["block-b-1"]);
    let action = app.on_key(key(KeyCode::Enter));
    assert!(matches!(action, Action::None), "{action:?}");
    assert_eq!(selected_block(&app), "block-b");
    assert_eq!(app.session, 1);
    assert_eq!(app.focus, Focus::Session);
    assert!(app.query.is_empty() && app.results.is_empty());
}

#[test]
fn a_pane_asked_for_earlier_does_not_pull_the_choice_away() {
    let mut app = listed_app();
    app.want = Some("block-a".to_owned());
    search_finds(&mut app, &["block-b-1"]);
    app.on_key(key(KeyCode::Enter));
    app.set_panes(vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        pane(
            "block-b",
            "beta/two",
            Status::Idle,
            &["Tune search", "Add coupons"],
        ),
    ]);
    assert_eq!(selected_block(&app), "block-b");
    assert_eq!(app.session, 1);
}

#[test]
fn a_click_on_a_result_that_is_not_selected_chooses_it() {
    let mut app = listed_app();
    search_finds(&mut app, &["block-a-0", "block-b-0"]);
    let action = press_on(&mut app, Target::Result(1));
    assert!(matches!(action, Action::None), "{action:?}");
    assert_eq!(selected_block(&app), "block-b");
    assert_eq!(app.session, 0);
    assert_ne!(app.focus, Focus::Search);
}

#[test]
fn a_result_no_pane_lists_opens_first_in_the_list_and_selected() {
    let mut app = listed_app();
    search_finds(&mut app, &["old-0"]);
    let action = press_on(&mut app, Target::Result(0));
    assert!(matches!(action, Action::None), "{action:?}");
    assert_eq!(app.panes.len(), 4);
    assert_eq!(app.pane, 0);
    let opened = &app.panes[0];
    assert!(opened.opened && opened.closed);
    assert_eq!(opened.block_id, "opened:old-0");
    assert_eq!(opened.sessions.len(), 1);
    assert_eq!(app.session, 0);
    assert_eq!(app.focus, Focus::Session);
    assert_eq!(
        app.current().map(|agent| agent.session_id.as_str()),
        Some("old-0")
    );
}

#[test]
fn choosing_an_opened_session_twice_leaves_one_opened_pane() {
    let mut app = listed_app();
    for _ in 0..2 {
        search_finds(&mut app, &["old-0"]);
        app.on_key(key(KeyCode::Enter));
    }
    assert_eq!(app.panes.iter().filter(|pane| pane.opened).count(), 1);
    assert_eq!(app.panes.len(), 4);
    assert_eq!(selected_block(&app), "opened:old-0");
}

#[test]
fn x_closes_the_selected_opened_pane_and_selects_the_first_pane() {
    let mut app = listed_app();
    search_finds(&mut app, &["old-0"]);
    app.on_key(key(KeyCode::Enter));
    app.on_key(key(KeyCode::Char('x')));
    assert!(app.panes.iter().all(|pane| !pane.opened));
    assert_eq!(app.panes.len(), 3);
    assert_eq!(app.pane, 0);
    assert_eq!(selected_block(&app), "block-a");
    // A pane Rex lists has no close.
    app.on_key(key(KeyCode::Char('x')));
    assert_eq!(app.panes.len(), 3);
}

#[test]
fn a_click_on_the_close_mark_closes_the_opened_pane() {
    let mut app = listed_app();
    search_finds(&mut app, &["old-0"]);
    app.on_key(key(KeyCode::Enter));
    let action = press_on(&mut app, Target::Close(0));
    assert!(matches!(action, Action::None), "{action:?}");
    assert!(app.panes.iter().all(|pane| !pane.opened));
    assert_eq!(selected_block(&app), "block-a");
}

#[test]
fn a_daemon_pane_that_comes_to_list_an_opened_session_replaces_it() {
    let mut app = listed_app();
    search_finds(&mut app, &["old-0"]);
    app.on_key(key(KeyCode::Enter));
    let mut panes = three_panes(&["Fix checkout"]);
    panes.push(pane("old", "gamma/three", Status::Working, &["Old work"]));
    app.set_panes(panes);
    assert!(app.panes.iter().all(|pane| !pane.opened));
    assert_eq!(selected_block(&app), "old");
    assert_eq!(app.session, 0);
}

#[test]
fn a_frame_without_the_session_list_leaves_its_anchor() {
    let mut app = App::new(None);
    let anchor = Anchor {
        id: EntryId {
            line: 100,
            index: 0,
        },
        line: 3,
        moved: 0,
    };
    app.scroll_mut(Focus::Session).anchor = Some(anchor);
    app.settle(&[(Focus::Panes, 0)], None, &[]);
    assert_eq!(app.scroll_of(Focus::Session).anchor, Some(anchor));
    app.settle(&[(Focus::Session, 5)], None, &[]);
    assert_eq!(app.scroll_of(Focus::Session).anchor, None);
}

#[test]
fn a_wheel_step_is_kept_beside_the_anchor_it_moves() {
    let mut app = App::new(None);
    app.scroll_lines(Focus::Session, 4);
    assert_eq!(app.scroll_of(Focus::Session).top, 4);
    let anchor = Anchor {
        id: EntryId {
            line: 100,
            index: 0,
        },
        line: 3,
        moved: 0,
    };
    app.scroll_mut(Focus::Session).anchor = Some(anchor);
    app.scroll_lines(Focus::Session, 2);
    app.scroll_lines(Focus::Session, -1);
    let scroll = app.scroll_of(Focus::Session);
    assert_eq!(scroll.anchor, Some(Anchor { moved: 1, ..anchor }));
    assert_eq!(scroll.top, 4);
}

/// A pointer report inside the window, over what `under` says.
fn pointer_at(app: &mut App, under: Under) {
    let under = Under {
        size: (100, 40),
        ..under
    };
    app.on_mouse(
        MouseEvent {
            kind: MouseEventKind::Moved,
            column: 10,
            row: 10,
            modifiers: KeyModifiers::NONE,
        },
        under,
    );
}

#[test]
fn the_header_folds_over_a_fixed_span_whatever_its_height_or_the_width() {
    for (cols, rows) in [(120, 12), (300, 4)] {
        let mut app = App::new(None);
        app.cols = cols;
        app.note_header(Some(rows));
        app.fold_to(HeaderFold::Folded);
        app.now += FOLD / 2;
        let mid = app.folded();
        assert!(mid > 0.0 && mid < 1.0, "{mid}");
        app.now += FOLD;
        assert!((app.folded() - 1.0).abs() < f32::EPSILON);
    }
}

#[test]
fn the_pointer_on_the_folded_header_draws_it_out_and_leaving_shuts_it() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    assert_eq!(app.peeked(), None);
    pointer_at(
        &mut app,
        Under {
            fold: true,
            ..Under::default()
        },
    );
    assert_eq!(app.peeked(), Some(0.0));
    app.now += Duration::from_secs(1);
    assert_eq!(app.peeked(), Some(1.0));
    // On the header drawn out, or back on the folded row, it stays.
    for under in [
        Under {
            peek: true,
            ..Under::default()
        },
        Under {
            fold: true,
            peek: true,
            ..Under::default()
        },
    ] {
        pointer_at(&mut app, under);
        app.now += Duration::from_secs(1);
        assert_eq!(app.peeked(), Some(1.0));
    }
    // Off both, it slides back.
    pointer_at(&mut app, Under::default());
    app.now += Duration::from_millis(20);
    assert!(app.peeked().is_some_and(|out| out > 0.0 && out < 1.0));
    app.now += Duration::from_secs(1);
    assert_eq!(app.peeked(), None);
}

#[test]
fn the_header_comes_back_for_a_pointer_that_returns_within_the_grace() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    let on_header = Under {
        peek: true,
        ..Under::default()
    };
    pointer_at(
        &mut app,
        Under {
            fold: true,
            ..Under::default()
        },
    );
    app.now += Duration::from_secs(1);
    pointer_at(&mut app, Under::default());
    app.now += GRACE / 2;
    pointer_at(&mut app, on_header);
    assert!(app.peek.is_some_and(|peek| peek.open));
    // Past the grace, the header drawn out is no longer the pointer's to
    // call back.
    pointer_at(&mut app, Under::default());
    app.now += GRACE * 2;
    pointer_at(&mut app, on_header);
    assert!(app.peek.is_some_and(|peek| !peek.open));
}

#[test]
fn a_pointer_past_the_window_edge_shuts_the_header_after_the_away_time() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    pointer_at(
        &mut app,
        Under {
            fold: true,
            ..Under::default()
        },
    );
    app.now += Duration::from_secs(1);
    app.on_mouse(
        MouseEvent {
            kind: MouseEventKind::Moved,
            column: 0,
            row: 0,
            modifiers: KeyModifiers::NONE,
        },
        Under {
            size: (100, 40),
            ..Under::default()
        },
    );
    assert!(app.wake_at().is_some());
    app.outside = app.outside.and_then(|at| at.checked_sub(AWAY * 2));
    assert!(app.tick());
    app.now += Duration::from_secs(1);
    assert_eq!(app.peeked(), None);
    assert_eq!(app.wake_at(), None);
}

#[test]
fn a_drawer_opened_after_the_pointer_left_stays_open() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    // The pointer reports from the window's border while no drawer is out,
    // and stays there past the time that shuts a drawer.
    let border = MouseEvent {
        kind: MouseEventKind::Moved,
        column: 0,
        row: 0,
        modifiers: KeyModifiers::NONE,
    };
    let under = Under {
        size: (100, 40),
        ..Under::default()
    };
    app.on_mouse(border, under);
    app.outside = app.outside.and_then(|at| at.checked_sub(AWAY * 2));
    assert!(app.outside.is_some());
    // The loop ticks on every wake, so the pointer is forgotten at once.
    assert!(!app.tick());
    assert_eq!(app.outside, None);
    // A window that replaces another opens with the drawer out.
    let mut carry = app.carry();
    carry.drawn_out = Some(Focus::Panes);
    app.restore(carry);
    assert_eq!(app.wake_at(), None);
    assert!(!app.tick());
    assert!(app.out(Focus::Panes));
}

#[test]
fn a_click_on_a_pane_puts_the_session_back_at_its_top() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    app.scroll_mut(Focus::Session).anchor = Some(Anchor {
        id: EntryId {
            line: 100,
            index: 0,
        },
        line: 3,
        moved: 0,
    });
    app.take_cleared();
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 3,
        row: 3,
        modifiers: KeyModifiers::NONE,
    };
    let under = Under {
        target: Some(Target::Pane(2)),
        ..Under::default()
    };
    app.on_mouse(click, under);
    assert_eq!(app.pane, 2);
    assert_eq!(app.scroll_of(Focus::Session), Scroll::default());
    // The loop drops the wheel reports waiting for the lists it reset.
    assert_eq!(app.take_cleared(), [Focus::Sessions, Focus::Session]);
    assert_eq!(app.take_cleared(), []);
}

#[test]
fn a_stand_in_lists_only_its_own_pane() {
    let app = stand_in(&["Fix checkout"]);
    let blocks: Vec<&str> = app
        .panes
        .iter()
        .map(|pane| pane.block_id.as_str())
        .collect();
    assert_eq!(blocks, [OWN]);
}

#[test]
fn a_full_app_lists_every_pane() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    assert_eq!(app.panes.len(), 3);
}

#[test]
fn a_stand_in_opens_on_the_sessions_only_when_the_pane_lists_them() {
    assert_eq!(stand_in(&["Fix checkout"]).focus, Focus::Session);
    assert_eq!(
        stand_in(&["Fix checkout", "Add coupons"]).focus,
        Focus::Sessions
    );
}

#[test]
fn no_key_takes_a_stand_in_to_the_panes_or_the_search() {
    let keys = [
        key(KeyCode::Char('1')),
        key(KeyCode::Char('h')),
        key(KeyCode::Left),
        key(KeyCode::Backspace),
        key(KeyCode::Tab),
        key(KeyCode::BackTab),
        key(KeyCode::Char('2')),
        key(KeyCode::Char('g')),
        key(KeyCode::Enter),
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
    ];
    for titles in [&["Fix checkout"][..], &["Fix checkout", "Add coupons"][..]] {
        let mut app = stand_in(titles);
        for press in keys {
            let action = app.on_key(press);
            assert!(
                !matches!(
                    action,
                    Action::GoTo {
                        session_id: _,
                        block_id: _,
                    } | Action::Search
                ),
                "{press:?} asked for {action:?}"
            );
            assert!(
                matches!(app.focus, Focus::Sessions | Focus::Session),
                "{press:?} moved focus to {:?}",
                app.focus
            );
        }
    }
}

#[test]
fn the_same_keys_reach_the_panes_in_the_full_app() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    app.on_key(key(KeyCode::Char('1')));
    assert_eq!(app.focus, Focus::Panes);
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    assert_eq!(app.focus, Focus::Search);
}

#[test]
fn a_click_on_the_search_or_a_paste_leaves_a_stand_in_as_it_was() {
    let mut app = stand_in(&["Fix checkout"]);
    let click = MouseEvent {
        kind: MouseEventKind::Down(MouseButton::Left),
        column: 3,
        row: 3,
        modifiers: KeyModifiers::NONE,
    };
    let under = Under {
        target: Some(Target::Search),
        ..Under::default()
    };
    assert_eq!(app.on_mouse(click, under), Action::None);
    assert_eq!(app.on_paste("coupons"), Action::None);
    assert_eq!(app.focus, Focus::Session);
    assert_eq!(app.query, "");
}

#[test]
fn a_paste_goes_into_a_stand_ins_active_filter() {
    let mut app = stand_in(&["Fix checkout", "Add coupons"]);
    app.on_key(key(KeyCode::Char('/')));
    app.on_paste("coupons");
    assert_eq!(app.filter(Focus::Sessions), "coupons");
    assert_eq!(app.query, "");
}

#[test]
fn esc_clears_a_stand_ins_filter_and_then_quits() {
    let mut app = stand_in(&["Fix checkout", "Add coupons"]);
    for press in [KeyCode::Char('/'), KeyCode::Char('a'), KeyCode::Enter] {
        app.on_key(key(press));
    }
    assert_eq!(app.filter(Focus::Sessions), "a");
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::None);
    assert_eq!(app.filter(Focus::Sessions), "");
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::Quit);
}

/// The scrollbar of `list`, `rows` tall at column 30 from row 4, drawn for
/// a view at `offset` of `total` lines.
fn track(list: Focus, rows: u16, (offset, total): (usize, usize)) -> Track {
    Track {
        list,
        area: Rect::new(30, 4, 1, rows),
        geometry: scrollbar::Geometry::new(offset, rows, total),
    }
}

fn pointer(kind: MouseEventKind, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column: 30,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn on_bar(list: Focus) -> Under {
    Under {
        target: Some(Target::Bar(list)),
        size: (100, 40),
        ..Under::default()
    }
}

const LEFT: MouseButton = MouseButton::Left;

#[test]
fn a_drag_keeps_the_grabbed_row_of_the_thumb_under_the_pointer() {
    let mut app = App::new(None);
    let bar = track(Focus::Panes, 20, (0, 100));
    app.settle(&[(Focus::Panes, 0)], None, &[bar]);
    // The thumb is 4 rows from the top; the press takes its third row.
    assert_eq!(bar.geometry.thumb(), (0, 4));
    app.on_mouse(pointer(MouseEventKind::Down(LEFT), 6), on_bar(Focus::Panes));
    assert_eq!(app.held_thumb(Focus::Panes), Some(0));
    app.on_mouse(pointer(MouseEventKind::Drag(LEFT), 11), Under::default());
    assert_eq!(app.held_thumb(Focus::Panes), Some(5));
    let offset = bar.geometry.offset_for_top(5);
    assert_eq!(
        u32::from(app.scroll_of(Focus::Panes).top),
        offset,
        "the list stands where a thumb 5 rows down stands for"
    );
    // Past the ends of the track the thumb stops at them.
    app.on_mouse(pointer(MouseEventKind::Drag(LEFT), 90), Under::default());
    assert_eq!(app.held_thumb(Focus::Panes), Some(16));
    assert_eq!(app.scroll_of(Focus::Panes).top, 80);
    app.on_mouse(pointer(MouseEventKind::Drag(LEFT), 0), Under::default());
    assert_eq!(app.held_thumb(Focus::Panes), Some(0));
    assert_eq!(app.scroll_of(Focus::Panes).top, 0);
    app.on_mouse(pointer(MouseEventKind::Up(LEFT), 0), Under::default());
    assert_eq!(app.dragging, None);
}

#[test]
fn a_drag_or_a_page_drops_the_wheel_reports_waiting_for_the_list() {
    let mut app = App::new(None);
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (0, 100))],
    );
    app.on_mouse(pointer(MouseEventKind::Down(LEFT), 4), on_bar(Focus::Panes));
    assert_eq!(app.take_cleared(), []);
    app.on_mouse(pointer(MouseEventKind::Drag(LEFT), 8), Under::default());
    assert_eq!(app.take_cleared(), [Focus::Panes]);
    app.on_mouse(pointer(MouseEventKind::Up(LEFT), 8), Under::default());
    app.on_mouse(
        pointer(MouseEventKind::Down(LEFT), 20),
        on_bar(Focus::Panes),
    );
    assert_eq!(app.take_cleared(), [Focus::Panes]);
}

#[test]
fn a_press_on_the_track_pages_the_list_by_its_height_toward_the_press() {
    let mut app = App::new(None);
    // A list 20 rows tall, the view at its top.
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (0, 100))],
    );
    app.on_mouse(
        pointer(MouseEventKind::Down(LEFT), 14),
        on_bar(Focus::Panes),
    );
    assert_eq!(app.dragging, None);
    assert_eq!(app.scroll_of(Focus::Panes).top, 20);
    // The thumb is now 4 rows down, so a press above it pages back.
    app.settle(
        &[(Focus::Panes, 20)],
        None,
        &[track(Focus::Panes, 20, (20, 100))],
    );
    app.on_mouse(pointer(MouseEventKind::Down(LEFT), 5), on_bar(Focus::Panes));
    assert_eq!(app.scroll_of(Focus::Panes).top, 0);
}

#[test]
fn a_press_on_a_bar_the_last_frame_did_not_draw_does_nothing() {
    let mut app = App::new(None);
    app.on_mouse(pointer(MouseEventKind::Down(LEFT), 6), on_bar(Focus::Panes));
    assert_eq!(app.dragging, None);
    assert_eq!(app.scroll_of(Focus::Panes), Scroll::default());
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (0, 100))],
    );
    // The next frame draws no bar, as when the list shrinks to fit.
    app.settle(&[(Focus::Panes, 0)], None, &[]);
    app.on_mouse(pointer(MouseEventKind::Down(LEFT), 6), on_bar(Focus::Panes));
    assert_eq!(app.dragging, None);
}

#[test]
fn a_bar_shows_while_its_list_scrolls_and_fades_out_after() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut app = App::new(None);
    assert_eq!(app.bar_shade(Focus::Panes, t0), Shade::Hidden);
    app.now = t0;
    app.scroll_lines(Focus::Panes, 2);
    let shades: Vec<Shade> = [0, 799, 800, 850, 999, 1000]
        .into_iter()
        .map(|at| app.bar_shade(Focus::Panes, t0 + ms(at)))
        .collect();
    assert_eq!(
        shades,
        [
            Shade::Rest,
            Shade::Rest,
            Shade::Fading(1),
            Shade::Fading(2),
            Shade::Fading(4),
            Shade::Hidden,
        ]
    );
    // Another list's bar is unaffected.
    assert_eq!(app.bar_shade(Focus::Sessions, t0), Shade::Hidden);
}

#[test]
fn a_key_that_moves_the_selection_shows_the_bar() {
    let t0 = Instant::now();
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    app.focus_on(Focus::Panes);
    app.now = t0;
    app.on_key(key(KeyCode::Down));
    assert_eq!(app.bar_shade(Focus::Panes, t0), Shade::Rest);
}

#[test]
fn the_pointer_on_a_bar_lights_it_and_leaving_starts_the_fade() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut app = App::new(None);
    app.now = t0;
    app.on_mouse(
        pointer(MouseEventKind::Moved, 8),
        Under {
            target: Some(Target::Bar(Focus::Panes)),
            size: (100, 40),
            ..Under::default()
        },
    );
    // However long it stays, the bar stays lit.
    assert_eq!(app.bar_shade(Focus::Panes, t0 + ms(60_000)), Shade::Lit);
    let left = t0 + ms(60_000);
    app.now = left;
    app.on_mouse(
        MouseEvent {
            column: 10,
            ..pointer(MouseEventKind::Moved, 8)
        },
        Under {
            size: (100, 40),
            ..Under::default()
        },
    );
    assert_eq!(app.bar_shade(Focus::Panes, left + ms(799)), Shade::Rest);
    assert_eq!(app.bar_shade(Focus::Panes, left + ms(1000)), Shade::Hidden);
}

#[test]
fn a_held_thumb_keeps_the_bar_lit_and_letting_go_starts_the_fade() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut app = App::new(None);
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (0, 100))],
    );
    app.now = t0;
    app.on_mouse(pointer(MouseEventKind::Down(LEFT), 4), on_bar(Focus::Panes));
    assert_eq!(app.bar_shade(Focus::Panes, t0 + ms(60_000)), Shade::Lit);
    let released = t0 + ms(60_000);
    app.now = released;
    app.on_mouse(pointer(MouseEventKind::Up(LEFT), 4), Under::default());
    assert_eq!(app.bar_shade(Focus::Panes, released + ms(799)), Shade::Rest);
    assert_eq!(
        app.bar_shade(Focus::Panes, released + ms(1000)),
        Shade::Hidden
    );
}

#[test]
fn the_loop_wakes_where_a_bar_changes_and_not_at_rest() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut app = App::new(None);
    app.now = t0;
    assert_eq!(app.bars_wake(), None);
    app.scroll_lines(Focus::Panes, 2);
    assert_eq!(app.bars_wake(), Some(t0 + ms(800)));
    app.now = t0 + ms(800);
    assert_eq!(app.bars_wake(), Some(t0 + ms(850)));
    app.now = t0 + ms(1000);
    assert_eq!(app.bars_wake(), None);
}

#[test]
fn losing_focus_lets_go_of_a_held_thumb_whose_place_is_asked_already() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut app = shown_app();
    app.settle(
        &[(Focus::Session, 0)],
        None,
        &[track(Focus::Session, 20, (0, 100))],
    );
    app.now = t0;
    app.on_mouse(
        pointer(MouseEventKind::Down(LEFT), 4),
        on_bar(Focus::Session),
    );
    app.found_seek(Some(Seek::Past(List::Activity, 0)));
    // Held, and asked for at once.
    assert_eq!(
        app.take_jump(|_, _| 7),
        Some(Jump {
            list: List::Activity,
            at: 0,
            path: PathBuf::from(TRANSCRIPT),
            ask: 1,
        })
    );
    app.on_blur();
    assert_eq!(app.dragging, None);
    assert_eq!(app.held_thumb(Focus::Session), None);
    assert_eq!(
        app.bar_shade(Focus::Session, t0 + ms(799)),
        Shade::Rest,
        "the bar fades from the moment it was let go of"
    );
    assert_eq!(app.take_jump(|_, _| 7), None);
}

#[test]
fn motion_with_no_button_lets_go_of_a_held_thumb_and_paging_resumes() {
    let mut app = shown_app();
    app.settle(
        &[(Focus::Session, 0)],
        None,
        &[track(Focus::Session, 20, (0, 100))],
    );
    app.on_mouse(
        pointer(MouseEventKind::Down(LEFT), 4),
        on_bar(Focus::Session),
    );
    assert!(app.holds_view());
    // The release was lost; the next report says no button is held.
    app.on_mouse(pointer(MouseEventKind::Moved, 9), on_bar(Focus::Session));
    assert_eq!(app.dragging, None);
    assert!(!app.holds_view());
}

/// The transcript of every session the fixtures make.
const TRANSCRIPT: &str = "/work/shop/session.jsonl";

/// An app that shows a session, with the Session list's bar drawn.
fn shown_app() -> App {
    let mut app = App::new(None);
    app.set_panes(vec![pane(
        "block-a",
        "alpha/one",
        Status::Idle,
        &["Fix login"],
    )]);
    app
}

/// An app whose thumb was let go of on a place no held entry covers, and
/// the request for it sent, numbered 1 and read in epoch 7.
fn asked_app() -> (App, Jump) {
    let mut app = shown_app();
    app.settle(
        &[(Focus::Session, 0)],
        None,
        &[track(Focus::Session, 20, (0, 100))],
    );
    app.now = Instant::now();
    app.on_mouse(
        pointer(MouseEventKind::Down(LEFT), 4),
        on_bar(Focus::Session),
    );
    app.found_seek(Some(Seek::Past(List::Activity, 0)));
    app.on_mouse(pointer(MouseEventKind::Up(LEFT), 4), Under::default());
    let jump = app.take_jump(|_, _| 7).expect("a jump on letting go");
    (app, jump)
}

#[test]
fn a_place_to_ask_for_wakes_the_loop_at_once_until_it_asks() {
    let t0 = Instant::now();
    let mut app = shown_app();
    app.settle(
        &[(Focus::Session, 0)],
        None,
        &[track(Focus::Session, 20, (0, 100))],
    );
    app.now = t0;
    app.on_mouse(
        pointer(MouseEventKind::Down(LEFT), 4),
        on_bar(Focus::Session),
    );
    app.found_seek(Some(Seek::Past(List::Activity, 0)));
    // Held, with no request sent and no drag report to draw.
    assert_eq!(app.jump_wake(), Some(t0));
    app.on_mouse(pointer(MouseEventKind::Up(LEFT), 4), Under::default());
    let later = t0 + Duration::from_millis(5);
    app.now = later;
    assert_eq!(app.jump_wake(), Some(later));
    // A drag report waits for its frame, which comes first.
    app.scroll_mut(Focus::Session).seek = Some(3);
    assert_eq!(app.jump_wake(), None);
    app.scroll_mut(Focus::Session).seek = None;
    // The request sent waits for its answer.
    assert!(app.take_jump(|_, _| 0).is_some());
    assert_eq!(app.jump_wake(), None);
}

#[test]
fn an_answer_for_another_transcript_never_lands() {
    let (mut app, jump) = asked_app();
    let other = Path::new("/work/shop/other.jsonl");
    assert!(app.expects(&jump.path, List::Activity, jump.ask, 7));
    assert!(!app.expects(other, List::Activity, jump.ask, 7));
    assert!(!app.awaits(other, List::Activity, jump.ask));
    // It is no answer to wait for, and gives nothing up.
    assert!(!app.answered(other, List::Activity, jump.ask, Some(7)));
    assert!(app.holds_view());
    assert!(app.answered(&jump.path, List::Activity, jump.ask, Some(7)));
}

#[test]
fn an_answer_awaited_but_not_landable_gives_up_the_place() {
    // Read in another generation, as after a rewrite of the transcript.
    let (mut app, jump) = asked_app();
    assert!(!app.answered(&jump.path, List::Activity, jump.ask, Some(8)));
    assert!(!app.holds_view());
    // No entries held for the transcript at all.
    let (mut app, jump) = asked_app();
    assert!(!app.answered(&jump.path, List::Activity, jump.ask, None));
    assert!(!app.holds_view());
}

#[test]
fn the_answer_to_a_request_stays_awaited_after_ctrl_f_and_gives_the_place_up() {
    let (mut app, jump) = asked_app();
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    assert_eq!(app.focus, Focus::Search);
    assert!(app.holds_view());
    // The answer comes in a generation the window left: the paging that
    // the place held back resumes.
    assert!(!app.answered(&jump.path, List::Activity, jump.ask, Some(8)));
    assert!(!app.holds_view());
}

#[test]
fn a_place_belongs_to_the_transcript_the_frame_found_it_in() {
    let (_, jump) = asked_app();
    assert_eq!(jump.path, Path::new(TRANSCRIPT));
}

#[test]
fn entries_all_held_already_leave_the_view_where_it_is() {
    let (mut app, _) = asked_app();
    let place = EntryId {
        line: 100,
        index: 0,
    };
    app.arrive(place, 0);
    assert!(!app.holds_view());
    assert_eq!(app.scroll_of(Focus::Session).anchor, None);
    let (mut app, _) = asked_app();
    app.arrive(place, 3);
    assert!(!app.holds_view());
    assert_eq!(
        app.scroll_of(Focus::Session).anchor.map(|anchor| anchor.id),
        Some(place)
    );
}

#[test]
fn a_thumb_that_moves_with_no_input_glides_to_its_row_and_input_moves_it_at_once() {
    let ms = Duration::from_millis;
    let t0 = Instant::now();
    let mut app = App::new(None);
    app.now = t0;
    // The thumb stands on row 0, then its list's counts change under it.
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (0, 100))],
    );
    assert_eq!(app.thumb_row(Focus::Panes, 0, t0), 0);
    // The frame that draws the new row keeps the thumb where it was.
    assert_eq!(app.thumb_row(Focus::Panes, 8, t0), 0);
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (40, 100))],
    );
    let at = |app: &App, after: u64| app.thumb_row(Focus::Panes, 8, t0 + ms(after));
    // A key that leaves the thumb where it was does not stop the glide.
    app.on_key(key(KeyCode::Char('x')));
    assert_eq!(at(&app, 50), 4);
    app.touched = false;
    assert_eq!(
        [
            at(&app, 0),
            at(&app, 25),
            at(&app, 50),
            at(&app, 99),
            at(&app, 100)
        ],
        [0, 2, 4, 7, 8]
    );
    assert_eq!(app.bars_wake(), Some(t0 + ms(16)));
    app.now = t0 + ms(100);
    assert_eq!(app.bars_wake(), None);
    // Input that moves the list moves the thumb with it, at once.
    app.now = t0 + ms(200);
    app.scroll_lines(Focus::Panes, 20);
    assert_eq!(app.thumb_row(Focus::Panes, 12, app.now), 12);
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (60, 100))],
    );
    assert_eq!(app.thumb_row(Focus::Panes, 12, app.now), 12);
}

#[test]
fn a_frame_that_draws_no_session_gives_up_a_drag_report_waiting_for_one() {
    let mut app = shown_app();
    app.scroll_mut(Focus::Session).seek = Some(3);
    assert!(app.seeking());
    app.settle(&[(Focus::Panes, 0)], None, &[]);
    assert!(!app.seeking());
    app.scroll_mut(Focus::Session).seek = Some(3);
    app.settle(&[(Focus::Session, 0)], None, &[]);
    assert!(!app.seeking());
}

#[test]
fn a_held_thumb_stays_under_the_pointer_while_the_counts_change() {
    let t0 = Instant::now();
    let mut app = App::new(None);
    app.now = t0;
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (0, 100))],
    );
    app.on_mouse(pointer(MouseEventKind::Down(LEFT), 4), on_bar(Focus::Panes));
    app.on_mouse(pointer(MouseEventKind::Drag(LEFT), 9), Under::default());
    assert_eq!(app.thumb_row(Focus::Panes, 0, t0), 5);
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 20, (40, 100))],
    );
    assert_eq!(app.thumb_row(Focus::Panes, 8, t0), 5);
}

#[test]
fn a_press_on_a_track_with_no_thumb_does_nothing() {
    let mut app = App::new(None);
    // A track of one row has no thumb.
    app.settle(
        &[(Focus::Panes, 0)],
        None,
        &[track(Focus::Panes, 1, (0, 100))],
    );
    app.on_mouse(pointer(MouseEventKind::Down(LEFT), 4), on_bar(Focus::Panes));
    assert_eq!(app.held_thumb(Focus::Panes), None);
    assert_eq!(app.scroll_of(Focus::Panes).top, 0);
    assert_eq!(app.take_cleared(), []);
    assert_eq!(app.bar_shade(Focus::Panes, Instant::now()), Shade::Hidden);
}

#[test]
fn a_bar_the_pointer_leaves_fades_whichever_way_it_goes() {
    let ms = Duration::from_millis;
    let t0 = Instant::now();
    let onto = Under {
        target: Some(Target::Bar(Focus::Panes)),
        size: (100, 40),
        ..Under::default()
    };
    let off = Under {
        size: (100, 40),
        ..Under::default()
    };
    let bar = |app: &mut App| {
        app.settle(
            &[(Focus::Panes, 0)],
            None,
            &[track(Focus::Panes, 20, (0, 100))],
        );
        app.now = t0;
        app.on_mouse(pointer(MouseEventKind::Moved, 8), onto);
        assert_eq!(app.bar_shade(Focus::Panes, t0), Shade::Lit);
    };
    // The window loses focus.
    let mut app = App::new(None);
    bar(&mut app);
    app.on_blur();
    assert_eq!(app.bar_shade(Focus::Panes, t0 + ms(799)), Shade::Rest);
    assert_eq!(app.bar_shade(Focus::Panes, t0 + ms(1000)), Shade::Hidden);
    // A release over another target.
    let mut app = App::new(None);
    bar(&mut app);
    app.on_mouse(pointer(MouseEventKind::Up(LEFT), 8), off);
    assert_eq!(app.bar_shade(Focus::Panes, t0 + ms(799)), Shade::Rest);
    assert_eq!(app.bar_shade(Focus::Panes, t0 + ms(1000)), Shade::Hidden);
}

#[test]
fn suspend_action_handles_draft_refusal_and_confirmed_force() {
    let mut app = App::new(None);
    app.set_panes(vec![
        pane("block-idle", "work/idle", Status::Idle, &["Fix lint"]),
        pane("block-stopped", "work/stopped", Status::Stopped, &["Old"]),
    ]);
    app.focus = Focus::Panes;

    // First `s` requests non-forced suspend of the selected live pane.
    assert_eq!(
        app.on_key(key(KeyCode::Char('s'))),
        Action::Suspend {
            block_id: "block-idle".to_owned(),
            force: false,
        }
    );

    // Daemon reports an unsent draft: notice explains how to force.
    app.note_suspend_draft(
        "block-idle".to_owned(),
        "pane block-idle has an unsent prompt draft",
    );
    assert!(
        app.notice
            .as_deref()
            .is_some_and(|n| n.contains("unsent prompt draft") && n.contains("press s again")),
        "{:?}",
        app.notice
    );

    // Confirming with a second `s` sends `force: true` and clears pending
    // force.
    assert_eq!(
        app.on_key(key(KeyCode::Char('s'))),
        Action::Suspend {
            block_id: "block-idle".to_owned(),
            force: true,
        }
    );
    assert_eq!(
        app.on_key(key(KeyCode::Char('s'))),
        Action::Suspend {
            block_id: "block-idle".to_owned(),
            force: false,
        }
    );

    // Pressing another key cancels pending forced confirmation.
    app.note_suspend_draft("block-idle".to_owned(), "unsent draft");
    let _ = app.on_key(key(KeyCode::Char('j')));
    assert_eq!(app.on_key(key(KeyCode::Char('s'))), Action::None);
}
