use ratatui::{
    Frame, Terminal,
    backend::TestBackend,
    layout::Rect,
    style::{Modifier, Style},
};
use rawr_core::{session::UNTITLED, status::Status};
use rstest::rstest;

use crate::{
    state::{
        App, Focus, Target,
        fixtures::{agent, pane},
    },
    theme,
    view::{
        Hits,
        format::{centre_on, thousands, when, wrap},
        sessions::{Row, lit, session_list, session_rows},
    },
};

fn render_rect(width: u16, height: u16, draw_fn: impl FnOnce(&mut Frame<'_>, Rect)) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    let area = Rect::new(0, 0, width, height);
    terminal
        .draw(|frame| draw_fn(frame, area))
        .expect("draw succeeds");
    let buf = terminal.backend().buffer();
    (0..height)
        .map(|y| {
            (0..width)
                .map(|x| buf[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_owned()
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ScratchMode {
    Hidden,
    Shown,
}

#[rstest]
#[case::focused_scratch_hidden(
    Focus::Sessions,
    ScratchMode::Hidden,
    Some(Target::Scratch),
    "+ 1 untitled sessions in temporary folders"
)]
#[case::unfocused_scratch_shown(
    Focus::Session,
    ScratchMode::Shown,
    Some(Target::Session(1)),
    "− hide 1 untitled sessions in temporary folders"
)]
fn session_list_renders_live_stopped_and_scratch_toggle(
    #[case] focus: Focus,
    #[case] scratch_mode: ScratchMode,
    #[case] hover: Option<Target>,
    #[case] expected_scratch_suffix: &str,
) {
    let show_scratch = scratch_mode == ScratchMode::Shown;
    let mut scratch = agent("block-a-2", UNTITLED);
    scratch.cwd = "/tmp/scratch-session".to_owned();
    let mut primary = pane(
        "block-a",
        "alpha/one",
        Status::Working,
        &["Fix login", "Tune search"],
    );
    primary.sessions[0].1 = true;
    primary.sessions.push((scratch, false));

    let mut app = App::new(None);
    app.set_panes(vec![primary]);
    app.view.focus = focus;
    app.view.session = 0;
    app.view.show_scratch = show_scratch;
    app.hover = hover;

    let selected = app.selected().expect("pane selected").clone();
    let mut hits = Hits::default();
    let mut used = 0;
    let lines = render_rect(80, 12, |frame, area| {
        used = session_list(frame, &app, area, &selected, &mut hits);
    });

    assert!(
        used >= 4,
        "expected header, rows, and scratch toggle: {used}"
    );
    assert_eq!(
        lines[0],
        if show_scratch { " Sessions  3" } else { " Sessions  2" }
    );
    assert!(
        lines
            .iter()
            .any(|line| line.trim() == expected_scratch_suffix),
        "{lines:?}"
    );
    assert!(
        hits.targets
            .iter()
            .any(|(_, target)| *target == Target::Scratch)
    );
}

#[test]
fn session_list_shows_empty_message_when_filter_matches_nothing() {
    let mut app = App::new(None);
    app.set_panes(vec![pane(
        "block-a",
        "alpha/one",
        Status::Idle,
        &["Fix login", "Tune search"],
    )]);
    app.view.focus = Focus::Sessions;
    *app.filter_mut(Focus::Sessions) = "nonexistent".to_owned();
    let selected = app.selected().expect("pane selected").clone();
    let mut hits = Hits::default();
    let lines = render_rect(60, 10, |frame, area| {
        session_list(frame, &app, area, &selected, &mut hits);
    });
    assert_eq!(lines[1], " No session matches “nonexistent”");
}

#[rstest]
#[case::search_list(Focus::Search, Some("cache"), Target::Result(0), Target::Result(1))]
#[case::sessions_list(Focus::Sessions, None, Target::Session(0), Target::Session(1))]
fn session_rows_renders_snippets_prompt_counts_and_targets(
    #[case] list: Focus,
    #[case] term: Option<&str>,
    #[case] first_target: Target,
    #[case] second_target: Target,
) {
    let mut primary = pane("block-a", "alpha/one", Status::Working, &["Fix login"]);
    primary.sessions[0].1 = true;
    let mut app = App::new(None);
    app.set_panes(vec![
        primary,
        pane("block-b", "beta/two", Status::Idle, &["Tune search"]),
    ]);
    app.view.focus = list;
    app.result = 0;
    app.view.session = 0;
    app.hover = Some(second_target);

    let live_here = agent("block-a-0", "Fix login");
    let unrecorded = agent("external-0", "External run");
    let resumable = agent("old-0", "Old work");
    let rows = [
        Row {
            index: 0,
            agent: &live_here,
            live: true,
            snippet: Some("Fix Cache hit and cache miss in parser"),
            prompts: Some(4),
        },
        Row {
            index: 1,
            agent: &unrecorded,
            live: true,
            snippet: None,
            prompts: None,
        },
        Row {
            index: 2,
            agent: &resumable,
            live: false,
            snippet: None,
            prompts: Some(0),
        },
    ];

    let mut hits = Hits::default();
    let lines = render_rect(80, 12, |frame, area| {
        session_rows(frame, &app, area, &rows, (list, term), &mut hits);
    });
    let targets: Vec<Target> = hits.targets.iter().map(|(_, target)| *target).collect();
    assert_eq!(
        targets,
        [
            first_target,
            second_target,
            match list {
                Focus::Search => Target::Result(2),
                Focus::Sessions | Focus::Panes | Focus::Session => Target::Session(2),
            }
        ]
    );
    assert_eq!(
        lines[2],
        match list {
            Focus::Search => "▌   /work/shop · Working in alpha/one · tab 1 · 4 prompts",
            Focus::Sessions | Focus::Panes | Focus::Session =>
                "▌   /work/shop · Working · 4 prompts",
        }
    );
    assert_eq!(lines[4], "    /work/shop · running");
    assert_eq!(lines[6], "    /work/shop · resumable");
}

#[rstest]
#[case::none_term("plain text", None, &[("plain text", false)])]
#[case::empty_term("plain text", Some(""), &[("plain text", false)])]
#[case::multiple_case_insensitive(
    "Fix Cache hit and CACHE miss",
    Some("cache"),
    &[("Fix ", false), ("Cache", true), (" hit and ", false), ("CACHE", true), (" miss", false)]
)]
#[case::unicode_lowercase_length_change("İtest", Some("test"), &[("İtest", false)])]
fn lit_highlights_every_matching_occurrence_and_falls_back_safely(
    #[case] text: &str,
    #[case] term: Option<&str>,
    #[case] expected: &[(&str, bool)],
) {
    let accent = Style::new().fg(theme::ACCENT).add_modifier(Modifier::BOLD);
    let spans = lit(text, term);
    let actual: Vec<(&str, bool)> = spans
        .iter()
        .map(|span| (span.content.as_ref(), span.style == accent))
        .collect();
    assert_eq!(actual, expected);
}

#[rstest]
#[case::fits_single_line("short text", 20, 3, &["short text"])]
#[case::breaks_at_space("alpha beta gamma delta", 12, 4, &["alpha beta", "gamma delta"])]
#[case::hard_breaks_long_word("supercalifragilistic", 10, 3, &["supercalif", "ragilistic"])]
#[case::truncates_last_allowed_line("alpha beta gamma delta epsilon", 12, 2, &["alpha beta", "gamma delta…"])]
fn format_wrap_splits_words_and_caps_line_count(
    #[case] text: &str,
    #[case] width: usize,
    #[case] most: usize,
    #[case] expected: &[&str],
) {
    assert_eq!(wrap(text, width, most), expected);
}

#[rstest]
#[case::zero(0, "0")]
#[case::under_thousand(999, "999")]
#[case::exact_thousand(1_000, "1k")]
#[case::hundreds_of_thousands(123_456, "123k")]
#[case::millions(1_500_000, "1.5M")]
fn format_thousands_compacts_counts(#[case] count: u64, #[case] expected: &str) {
    assert_eq!(thousands(count), expected);
}

#[test]
fn format_when_handles_winter_summer_and_invalid_timestamps() {
    let winter = when("2020-01-15T12:30:00.000Z");
    let summer = when("2020-06-15T12:30:00.000Z");
    assert!(winter.ends_with("d ago"), "{winter}");
    assert!(summer.ends_with("d ago"), "{summer}");
    assert_eq!(when("not-a-timestamp"), "not-a-timestamp");
}

#[rstest]
#[case::no_term("prefix middle suffix", None, 15, "prefix middle suffix")]
#[case::missing_term("prefix middle suffix", Some("zzz"), 15, "prefix middle suffix")]
#[case::near_start("prefix middle suffix", Some("pref"), 15, "prefix middle suffix")]
#[case::far_into_line("0123456789abcdefghijTARGETxyz", Some("target"), 15, "…ghijTARGETxyz")]
fn format_centre_on_shifts_long_snippets_around_match(
    #[case] snippet: &str,
    #[case] term: Option<&str>,
    #[case] room: usize,
    #[case] expected: &str,
) {
    assert_eq!(centre_on(snippet, term, room), expected);
}
