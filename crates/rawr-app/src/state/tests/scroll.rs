use std::time::{Duration, Instant};

use ratatui::crossterm::event::{KeyCode, MouseEvent, MouseEventKind};
use rstest::rstest;

use super::{LEFT, key, on_bar, pointer, three_panes, track};
use crate::{
    scrollbar::Shade,
    state::{App, Focus, Scroll, Target, Under},
};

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

#[rstest]
#[case::at_scroll(0, Shade::Rest)]
#[case::before_fade(799, Shade::Rest)]
#[case::fade_step_1(800, Shade::Fading(1))]
#[case::fade_step_2(850, Shade::Fading(2))]
#[case::fade_step_4(999, Shade::Fading(4))]
#[case::hidden(1000, Shade::Hidden)]
fn a_bar_shows_while_its_list_scrolls_and_fades_out_after(
    #[case] elapsed_ms: u64,
    #[case] want: Shade,
) {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut app = App::new(None);
    assert_eq!(app.bar_shade(Focus::Panes, t0), Shade::Hidden);
    app.now = t0;
    app.scroll_lines(Focus::Panes, 2);
    assert_eq!(app.bar_shade(Focus::Panes, t0 + ms(elapsed_ms)), want);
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
