use std::time::Instant;

use ratatui::{crossterm::event::MouseEventKind, style::Style};
use rstest::rstest;

use super::{LEFT, Rig, at, calls, read_args};
use crate::{
    state::{Focus, Target},
    theme,
};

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
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    rig.pointer(MouseEventKind::Drag(LEFT), x, y + 5);
    let shown = rig.entries();
    let size = usize::try_from(size).expect("a small number");
    assert_eq!(
        rows_of(&rig.glyphs(), "█"),
        (5..5 + size).collect::<Vec<_>>()
    );
    assert_eq!(rig.track().geometry.thumb().0, 5);
    let offset = usize::try_from(track.geometry.offset_for_top(5)).expect("a small number");
    let expected = format!("file-{}.rs", 299 - offset);
    assert_eq!(read_args(&shown).first().copied(), Some(expected.as_str()));
}

#[test]
fn a_drag_goes_on_when_the_pointer_leaves_the_bar_column() {
    let mut rig = Rig::new(300);
    rig.draw();
    let track = rig.track();
    let (x, y) = (track.area.x, track.area.y);
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    rig.pointer(MouseEventKind::Drag(LEFT), x - 30, y + 5);
    rig.draw();
    assert_eq!(rig.track().geometry.thumb().0, 5);
    rig.pointer(MouseEventKind::Up(LEFT), x - 30, y + 5);
    assert_eq!(rig.app.held_thumb(Focus::Session), None);
}

#[test]
fn a_press_on_the_track_below_the_thumb_pages_down_by_the_lists_height() {
    let mut rig = Rig::new(300);
    rig.draw();
    let track = rig.track();
    let height = usize::from(track.area.height);
    rig.pointer(
        MouseEventKind::Down(LEFT),
        track.area.x,
        track.area.bottom() - 1,
    );
    let shown = rig.entries();
    let expected = format!("file-{}.rs", 299 - height);
    assert_eq!(read_args(&shown).first().copied(), Some(expected.as_str()));
    // The wheel reports read before the press are stale.
    assert_eq!(rig.app.take_cleared(), [Focus::Session]);
    // A press above the thumb pages back to the top.
    let thumb = rig.track().geometry.thumb().0;
    assert!(thumb > 0);
    rig.pointer(MouseEventKind::Down(LEFT), track.area.x, track.area.y);
    assert_eq!(
        read_args(&rig.entries()).first().copied(),
        Some("file-299.rs")
    );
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

#[rstest]
#[case::at_scroll(0, "┃", Some(theme::line()))]
#[case::hold_end(799, "┃", Some(theme::line()))]
#[case::fade_step_1(800, "┃", Some(theme::fading(1)))]
#[case::fade_step_2(899, "┃", Some(theme::fading(2)))]
#[case::fade_step_4(999, "┃", Some(theme::fading(4)))]
#[case::hidden_at_fade_end(1000, " ", None)]
#[case::hidden_after(1500, " ", None)]
fn the_bar_shows_while_the_list_scrolls_and_is_gone_a_second_after(
    #[case] elapsed_ms: u64,
    #[case] expected_glyph: &str,
    #[case] expected_style: Option<Style>,
) {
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
    let first = rig.draw();
    rig.app.now = at(t0, elapsed_ms);
    let rows = rig.draw();
    let track = rig.track();
    let top = u16::try_from(track.geometry.thumb().0).expect("a small number");
    let cell = &rig.terminal.backend().buffer()[(track.area.x, track.area.y + top)];
    // A blank cell has no colour of its own to compare.
    let ink = (cell.symbol() != " ").then(|| cell.style().fg).flatten();
    assert_eq!(
        (cell.symbol(), ink),
        (expected_glyph, expected_style.and_then(|style| style.fg)),
        "at {elapsed_ms} ms"
    );
    // The text keeps its columns whether the bar shows or not.
    let column = usize::from(track.area.x);
    assert!(
        rows.iter()
            .zip(first.iter())
            .all(|(now, then)| now.chars().take(column).eq(then.chars().take(column))),
        "at {elapsed_ms} ms the text moved"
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
    rig.pointer(MouseEventKind::Moved, track.area.x, track.area.bottom() - 1);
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
    rig.pointer(MouseEventKind::Moved, 10, 10);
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
    rig.pointer(MouseEventKind::Down(LEFT), x, y);
    // One row down stands for a place among the 300 held.
    rig.pointer(MouseEventKind::Drag(LEFT), x, y + 1);
    // The rows, less the thumb at their end.
    let text = |rig: &mut Rig| -> Vec<String> {
        rig.entries()
            .iter()
            .map(|row| row.trim_end_matches(['█', '┃', ' ']).to_owned())
            .collect()
    };
    let held = text(&mut rig);
    assert_ne!(read_args(&held).first().copied(), Some("file-5799.rs"));
    for row in 2..track.area.height {
        rig.pointer(MouseEventKind::Drag(LEFT), x, y + row);
        assert_eq!(text(&mut rig), held, "row {row}");
    }
    // The thumb is at the bottom of the track all the same.
    assert_eq!(rig.glyphs().last().map(String::as_str), Some("█"));
}
