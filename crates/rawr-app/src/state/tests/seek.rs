use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEventKind};
use rawr_core::{
    facts::{EntryId, List},
    protocol::ToDaemon,
    status::Status,
};

use super::{LEFT, on_bar, pointer, track};
use crate::{
    history::PAGE,
    scrollbar::Shade,
    state::{App, Focus, Seek, Under, fixtures::pane},
};

/// The transcript of every session the fixtures make.
const TRANSCRIPT: &str = "/work/shop/session.jsonl";

/// Unpacks a [`ToDaemon::Around`] jump request into `(list, at, path, ask)`.
fn around(message: Option<ToDaemon>) -> Option<(List, u64, PathBuf, u64)> {
    let message = message?;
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
    Some((list, at, path, ask))
}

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
fn asked_app() -> (App, PathBuf, u64) {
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
    let (_, _, path, ask) = around(app.take_jump(|_, _| 7)).expect("a jump on letting go");
    (app, path, ask)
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
        around(app.take_jump(|_, _| 7)),
        Some((List::Activity, 0, PathBuf::from(TRANSCRIPT), 1))
    );
    app.on_blur();
    assert_eq!(app.dragging, None);
    assert_eq!(app.held_thumb(Focus::Session), None);
    assert_eq!(
        app.bar_shade(Focus::Session, t0 + ms(799)),
        Shade::Rest,
        "the bar fades from the moment it was let go of"
    );
    assert_eq!(around(app.take_jump(|_, _| 7)), None);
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
    let (mut app, path, ask) = asked_app();
    let other = Path::new("/work/shop/other.jsonl");
    assert!(app.expects(&path, List::Activity, ask, 7));
    assert!(!app.expects(other, List::Activity, ask, 7));
    assert!(!app.awaits(other, List::Activity, ask));
    // It is no answer to wait for, and gives nothing up.
    assert!(!app.answered(other, List::Activity, ask, Some(7)));
    assert!(app.holds_view());
    assert!(app.answered(&path, List::Activity, ask, Some(7)));
}

#[test]
fn an_answer_awaited_but_not_landable_gives_up_the_place() {
    // Read in another generation, as after a rewrite of the transcript.
    let (mut app, path, ask) = asked_app();
    assert!(!app.answered(&path, List::Activity, ask, Some(8)));
    assert!(!app.holds_view());
    // No entries held for the transcript at all.
    let (mut app, path, ask) = asked_app();
    assert!(!app.answered(&path, List::Activity, ask, None));
    assert!(!app.holds_view());
}

#[test]
fn the_answer_to_a_request_stays_awaited_after_ctrl_f_and_gives_the_place_up() {
    let (mut app, path, ask) = asked_app();
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    assert_eq!(app.view.focus, Focus::Search);
    assert!(app.holds_view());
    // The answer comes in a generation the window left: the paging that
    // the place held back resumes.
    assert!(!app.answered(&path, List::Activity, ask, Some(8)));
    assert!(!app.holds_view());
}

#[test]
fn a_place_belongs_to_the_transcript_the_frame_found_it_in() {
    let (_, path, _) = asked_app();
    assert_eq!(path, Path::new(TRANSCRIPT));
}

#[test]
fn entries_all_held_already_leave_the_view_where_it_is() {
    let (mut app, _, _) = asked_app();
    let place = EntryId {
        line: 100,
        index: 0,
    };
    app.arrive(place, 0);
    assert!(!app.holds_view());
    assert_eq!(app.scroll_of(Focus::Session).anchor, None);
    let (mut app, _, _) = asked_app();
    app.arrive(place, 3);
    assert!(!app.holds_view());
    assert_eq!(
        app.scroll_of(Focus::Session).anchor.map(|anchor| anchor.id),
        Some(place)
    );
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
