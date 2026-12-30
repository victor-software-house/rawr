use std::{
    io::{self, Write as _},
    time::{Duration, Instant},
};

use indoc::formatdoc;
use insta::assert_snapshot;
use ratatui::{
    crossterm::event::{KeyModifiers, MouseEvent, MouseEventKind},
    layout::Rect,
};
use rawr_core::facts::Outcome;

use super::{LEFT, Rig, header_rows_of, read_args};
use crate::{
    state::{Action, Button, Target},
    view::Hits,
};

fn button_area(hits: &Hits, button: Button) -> Option<Rect> {
    hits.targets
        .iter()
        .find(|(_, target)| *target == Target::Button(button))
        .map(|(area, _)| *area)
}

/// The time of the frame at the 99th percentile of `times`.
fn p99(times: &mut [Duration]) -> Duration {
    times.sort();
    times[times.len() * 99 / 100]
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
        if place.is_multiple_of(3) {
            call.more = Some(formatdoc! {"
                # Step {place}

                Read the file, then change the total
                and the tax code in it.

                - first
                - second"});
        }
        if place.is_multiple_of(5) {
            call.result = Some(Outcome {
                text: formatdoc! {"
                    line one of {place}
                    line two
                    line three"},
                error: place.is_multiple_of(10),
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
        let wide = if step.is_multiple_of(2) { 90 } else { 120 };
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
    let _ = writeln!(
        io::stderr(),
        "scrolling: p99 {scroll:?}, max {:?}; after a width change: first {first:?}, p99 {resize:?}, max {:?}",
        scrolling.last().expect("frames"),
        resized.last().expect("frames"),
    );
    assert!(scroll < Duration::from_millis(2), "p99 {scroll:?}");
}

#[test]
fn scrolling_the_activity_tab_folds_the_header_and_the_list_gains_eight_rows() {
    let mut rig = Rig::new(300);
    let unfolded = rig.entries();
    let tabs_unfolded = header_rows_of(&rig.draw());
    rig.scroll(10);
    rig.draw();
    // The anchor entry stays on the top row as the header folds.
    let first = rig.entries();
    assert_eq!(read_args(&first).first().copied(), Some("file-289.rs"));
    rig.app.now += Duration::from_millis(30);
    assert_eq!(
        read_args(&rig.entries()).first().copied(),
        Some("file-289.rs")
    );
    rig.app.now += Duration::from_secs(1);
    let folded = rig.entries();
    assert_eq!(read_args(&folded).first().copied(), Some("file-289.rs"));
    assert_eq!(folded.len(), unfolded.len() + 8);
    let rows = rig.draw();
    assert_eq!(header_rows_of(&rows), 4, "{rows:?}");
    assert!(tabs_unfolded > 8, "{tabs_unfolded}");
    // One row holds the status, the pane's name and the session's title.
    assert_snapshot!("folded_header_stub", rows[3].trim_end());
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
    assert_eq!(read_args(&back).first().copied(), Some("file-299.rs"));
    rig.draw();
    assert_eq!(rig.hits.folded, None);
    assert!(button_area(&rig.hits, Button::Resume).is_some());
}

#[test]
fn the_pointer_on_the_folded_header_draws_it_out_over_the_list_and_it_takes_a_click() {
    let mut rig = Rig::new(300);
    rig.scroll(10);
    rig.draw();
    rig.app.now += Duration::from_secs(1);
    let folded = rig.draw();
    assert_eq!(button_area(&rig.hits, Button::Resume), None);
    // The pointer moves onto the folded row.
    let row = rig.hits.folded.expect("the header is folded");
    rig.pointer(MouseEventKind::Moved, row.x + 3, row.y);
    assert!(rig.app.peeked().is_some());
    rig.app.now += Duration::from_secs(1);
    let out = rig.draw();
    let resume = button_area(&rig.hits, Button::Resume).expect("the header is drawn out");
    let at = usize::from(resume.y);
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
    let (column, row) = (resume.x, resume.y);
    let under = rig.hits.under(column, row);
    assert_eq!(under.target, Some(Target::Button(Button::Resume)));
    let action = rig.app.on_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(LEFT),
            column,
            row,
            modifiers: KeyModifiers::NONE,
        },
        under,
    );
    assert!(matches!(action, Action::Resume(_)), "{action:?}");
    // Off the header and the folded row, it slides back.
    rig.pointer(MouseEventKind::Moved, 100, 30);
    rig.app.now += Duration::from_secs(1);
    assert_eq!(rig.app.peeked(), None);
    rig.draw();
    assert_eq!(button_area(&rig.hits, Button::Resume), None);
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
