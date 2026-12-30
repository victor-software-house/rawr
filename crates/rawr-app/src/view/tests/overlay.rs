use std::path::PathBuf;

use ratatui::{Frame, Terminal, backend::TestBackend, layout::Rect};
use rawr_core::{catalog::Hit, session::Agent};
use rstest::rstest;

use super::Rig;
use crate::{
    state::{App, Focus, Target},
    view::{
        HelpMode, Hits,
        overlay::{help, search_box, search_overlay},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilterState {
    Idle,
    Active,
}

fn render_with(width: u16, height: u16, draw_fn: impl FnOnce(&mut Frame<'_>)) -> Vec<String> {
    let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("test terminal");
    terminal.draw(draw_fn).expect("draw overlay");
    let buffer = terminal.backend().buffer();
    (0..buffer.area.height)
        .map(|y| {
            (0..buffer.area.width)
                .map(|x| buffer[(x, y)].symbol())
                .collect::<String>()
        })
        .collect()
}

fn sample_hit(id: &str, title: &str) -> Hit {
    Hit {
        agent: Agent {
            session_id: id.to_owned(),
            cwd: "/work/shop".to_owned(),
            title: title.to_owned(),
            transcript: PathBuf::from(format!("/work/shop/{id}.jsonl")),
            updated: Some(1_760_000_000),
            scratch: false,
            subagents: 0,
        },
        snippet: Some("matching checkout snippet".to_owned()),
        prompts: 3,
    }
}

#[test]
fn search_overlay_renders_empty_prompt_matches_and_deep_progress() {
    let mut app = App::new(None);
    app.view.focus = Focus::Search;
    let area = Rect::new(0, 0, 100, 18);

    let mut empty_hits = Hits::default();
    let empty_rows = render_with(100, 18, |frame| {
        search_overlay(frame, &app, area, &mut empty_hits);
    });
    let empty_prompt = empty_rows.get(1).map_or("", String::as_str);
    assert_eq!(
        empty_prompt.trim_matches(|ch: char| ch == '│' || ch.is_whitespace()),
        "Type to search prompts, titles, folders, and what Claude wrote"
    );

    app.view.query = "checkout".to_owned();
    app.deep = true;
    app.read = (2, 5);
    app.results = vec![sample_hit("sess-1", "Fix checkout")];
    let mut match_hits = Hits::default();
    let match_rows = render_with(100, 18, |frame| {
        search_overlay(frame, &app, area, &mut match_hits);
    });
    let header = match_rows.get(1).map_or("", String::as_str);
    assert_eq!(
        header.trim_matches(|ch: char| ch == '│' || ch.is_whitespace()),
        "Matches  1  · reading transcripts 2/5…"
    );
    assert!(match_rows.iter().any(|row| row.contains("Fix checkout")));
}

#[rstest]
#[case::panes_idle(Focus::Panes, FilterState::Idle, "", None, "/ filter panes")]
#[case::sessions_filtering(Focus::Sessions, FilterState::Active, "login", None, "/ login")]
#[case::session_hovered(
    Focus::Session,
    FilterState::Idle,
    "",
    Some(Target::Search),
    "/ filter this tab"
)]
#[case::search_typing(Focus::Search, FilterState::Idle, "auth", None, "❯ auth")]
fn search_box_renders_modes_cursor_and_notice(
    #[case] focus: Focus,
    #[case] filtering: FilterState,
    #[case] typed: &str,
    #[case] hover: Option<Target>,
    #[case] expected_prefix: &str,
) {
    let mut app = App::new(None);
    app.view.focus = focus;
    app.filtering = filtering == FilterState::Active;
    app.hover = hover;
    if focus == Focus::Search {
        app.view.query = typed.to_owned();
    } else if !typed.is_empty() {
        *app.filter_mut(focus) = typed.to_owned();
    }
    app.notice = Some("daemon reconnecting".to_owned());

    let area = Rect::new(0, 0, 80, 3);
    let mut hits = Hits::default();
    let rows = render_with(80, 3, |frame| {
        search_box(frame, &app, area, &mut hits);
    });
    let middle = rows[1].trim_matches(|ch: char| ch == '│' || ch.is_whitespace());
    assert!(middle.starts_with(expected_prefix), "{middle}");
    assert!(rows[2].contains("▲ daemon reconnecting"), "{}", rows[2]);
    assert_eq!(
        hits.cursor.is_some(),
        focus == Focus::Search || filtering == FilterState::Active
    );
}

#[test]
fn search_box_renders_stand_in_hint_without_global_search() {
    let mut app = App::new(Some("sess-stand-in".to_owned()));
    app.view.focus = Focus::Sessions;
    let area = Rect::new(0, 0, 80, 3);
    let mut hits = Hits::default();
    let rows = render_with(80, 3, |frame| {
        search_box(frame, &app, area, &mut hits);
    });
    let middle = rows[1].trim_matches(|ch: char| ch == '│' || ch.is_whitespace());
    assert_eq!(middle, "/ filter sessions");
}

#[rstest]
#[case::full(HelpMode::Full, "ctrl+f")]
#[case::stand_in(HelpMode::StandIn, "resume the session here")]
fn help_modal_renders_mode_specific_bindings(
    #[case] mode: HelpMode,
    #[case] expected_snippet: &str,
) {
    let rows = render_with(90, 26, |frame| help(frame, mode));
    assert!(
        rows.iter().any(|row| row.contains(expected_snippet)),
        "missing {expected_snippet} in help modal"
    );
}

#[derive(Clone, Copy)]
enum OverlayView {
    Help,
    Search,
}

#[rstest]
#[case::help(OverlayView::Help, "any key closes")]
#[case::search(OverlayView::Search, "Search every session")]
fn draw_renders_overlays_through_rig(#[case] overlay: OverlayView, #[case] expected: &str) {
    let mut rig = Rig::new(2);
    match overlay {
        OverlayView::Help => rig.app.help = true,
        OverlayView::Search => rig.app.view.focus = Focus::Search,
    }
    let rows = rig.draw();
    assert!(rows.iter().any(|row| row.contains(expected)));
}
