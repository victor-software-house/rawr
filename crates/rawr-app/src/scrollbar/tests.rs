use rstest::rstest;

use super::*;

const fn ms(ms: u64) -> Duration {
    Duration::from_millis(ms)
}

/// The thumb touches an end of the track only when the view is at that
/// end, and its size rounds the share in view.
#[rstest]
#[case::at_top(0, 15, 400, 0, 1)]
#[case::one_past_top(1, 15, 400, 1, 1)]
#[case::middle(200, 15, 400, 7, 1)]
#[case::one_before_bottom(384, 15, 400, 13, 1)]
#[case::at_bottom(385, 15, 400, 14, 1)]
#[case::near_bottom_long_list(1969, 30, 2000, 28, 1)]
#[case::half_list_in_view(5, 30, 60, 3, 15)]
#[case::large_thumb_near_top(4, 20, 29, 3, 14)]
#[case::large_thumb_at_bottom(9, 20, 29, 6, 14)]
fn the_thumb_touches_an_end_only_with_the_view_there(
    #[case] offset: u32,
    #[case] visible: u32,
    #[case] total: u32,
    #[case] start: u32,
    #[case] size: u32,
) {
    let geometry = Geometry {
        offset,
        visible,
        total,
    };
    assert_eq!(
        geometry.thumb(),
        (start, size),
        "offset {offset} of {total} in {visible} rows"
    );
}

#[rstest]
#[case::above_track(-3, 0)]
#[case::top(0, 0)]
#[case::row_one(1, 28)]
#[case::middle(7, 193)]
#[case::before_bottom(13, 358)]
#[case::bottom(14, 385)]
#[case::past_bottom(20, 385)]
fn a_thumb_row_gives_back_the_offset_that_puts_it_there(#[case] top: i64, #[case] offset: u32) {
    let geometry = Geometry {
        offset: 0,
        visible: 15,
        total: 400,
    };
    assert_eq!(
        geometry.offset_for_top(top),
        offset,
        "offset_for_top({top})"
    );
}

#[test]
fn a_track_of_one_row_has_no_thumb() {
    let geometry = Geometry::new(3, 1, 100);
    assert!(geometry.shown());
    assert_eq!(geometry.thumb(), (0, 0));
    assert_eq!(geometry.offset_for_top(1), 0);
}

#[test]
fn a_view_between_the_ends_has_no_thumb_where_one_row_of_room_would_put_it_at_an_end() {
    // 3 rows in view of 6 lines: the thumb takes 2 rows, so there is 1 row
    // of room, which are the two ends.
    let thumb = |offset| {
        Geometry {
            offset,
            visible: 3,
            total: 6,
        }
        .thumb()
    };
    assert_eq!(thumb(0), (0, 2));
    assert_eq!(thumb(1), (0, 0));
    assert_eq!(thumb(2), (0, 0));
    assert_eq!(thumb(3), (1, 2));
}

#[test]
fn a_list_that_fits_has_no_bar() {
    let geometry = Geometry::new(0, 20, 20);
    assert!(!geometry.shown());
    assert_eq!(geometry.thumb(), (0, 0));
    assert_eq!(geometry.offset_for_top(5), 0);
}

#[test]
fn a_press_lands_on_the_thumb_with_its_grab_row_or_on_the_track() {
    let thumb = (7, 3);
    assert_eq!(press(thumb, 7), Press::Thumb { grab: 0 });
    assert_eq!(press(thumb, 9), Press::Thumb { grab: 2 });
    assert_eq!(press(thumb, 6), Press::Track { above: true });
    assert_eq!(press(thumb, 10), Press::Track { above: false });
}

#[rstest]
#[case::touch_start(0, Shade::Rest)]
#[case::hold_end(799, Shade::Rest)]
#[case::fade_step_1_start(800, Shade::Fading(1))]
#[case::fade_step_1_end(849, Shade::Fading(1))]
#[case::fade_step_2_start(850, Shade::Fading(2))]
#[case::fade_step_2_end(899, Shade::Fading(2))]
#[case::fade_step_3_start(900, Shade::Fading(3))]
#[case::fade_step_3_end(949, Shade::Fading(3))]
#[case::fade_step_4_start(950, Shade::Fading(4))]
#[case::fade_step_4_end(999, Shade::Fading(4))]
#[case::hidden_at_fade_end(1000, Shade::Hidden)]
#[case::hidden_long_after(5000, Shade::Hidden)]
fn the_bar_holds_then_fades_in_four_steps_then_goes(#[case] elapsed_ms: u64, #[case] want: Shade) {
    let t0 = Instant::now();
    let mut fade = Fade::default();
    assert_eq!(fade.shade(t0, Highlight::Unlit), Shade::Hidden);
    fade.touch(t0);
    assert_eq!(fade.shade(t0 + ms(elapsed_ms), Highlight::Unlit), want);
}

#[test]
fn the_pointer_or_a_held_thumb_lights_the_bar_whatever_its_age() {
    let t0 = Instant::now();
    let mut fade = Fade::default();
    assert_eq!(fade.shade(t0, Highlight::Lit), Shade::Lit);
    fade.touch(t0);
    assert_eq!(fade.shade(t0 + ms(5000), Highlight::Lit), Shade::Lit);
    assert_eq!(fade.next_change(t0, Highlight::Lit), None);
}

#[test]
fn the_bar_asks_to_be_drawn_where_its_shade_changes() {
    let t0 = Instant::now();
    let mut fade = Fade::default();
    assert_eq!(fade.next_change(t0, Highlight::Unlit), None);
    fade.touch(t0);
    let mut wakes = Vec::new();
    let mut now = t0;
    while let Some(next) = fade.next_change(now, Highlight::Unlit) {
        wakes.push(next.duration_since(t0));
        now = next;
    }
    assert_eq!(wakes, [ms(800), ms(850), ms(900), ms(950), ms(1000)]);
}

#[test]
fn the_thumb_draws_in_its_rows_only() {
    let track = Rect::new(4, 2, 1, 6);
    let mut buf = Buffer::empty(Rect::new(0, 0, 8, 10));
    draw(&mut buf, track, (1, 2), Shade::Rest);
    let column: Vec<&str> = (2..8).map(|y| buf[(4, y)].symbol()).collect();
    assert_eq!(column, [" ", "┃", "┃", " ", " ", " "]);
    draw(&mut buf, track, (3, 1), Shade::Lit);
    assert_eq!(buf[(4, 5)].symbol(), "█");
    let mut blank = Buffer::empty(Rect::new(0, 0, 8, 10));
    draw(&mut blank, track, (1, 2), Shade::Hidden);
    assert_eq!(blank, Buffer::empty(Rect::new(0, 0, 8, 10)));
}
