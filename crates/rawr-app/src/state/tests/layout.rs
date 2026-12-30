use std::time::Duration;

use ratatui::crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind};
use rawr_core::facts::EntryId;
use rstest::rstest;

use super::{LEFT, three_panes};
use crate::state::{
    Anchor, App, Focus, Scroll, Target, Under,
    model::{AWAY, FOLD, GRACE, HeaderFold},
};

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

#[rstest]
#[case::narrow_tall(120, 12)]
#[case::wide_short(300, 4)]
fn the_header_folds_over_a_fixed_span_whatever_its_height_or_the_width(
    #[case] cols: u16,
    #[case] rows: u16,
) {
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

#[rstest]
#[case::on_peek(Under { peek: true, ..Under::default() })]
#[case::on_fold_and_peek(Under { fold: true, peek: true, ..Under::default() })]
fn the_pointer_on_the_folded_header_draws_it_out_and_leaving_shuts_it(#[case] keep_under: Under) {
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
    pointer_at(&mut app, keep_under);
    app.now += Duration::from_secs(1);
    assert_eq!(app.peeked(), Some(1.0));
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
        kind: MouseEventKind::Down(LEFT),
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
