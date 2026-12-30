use insta::{Settings, assert_snapshot};
use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers},
};
use rawr_core::{catalog::Hit, facts::Facts, protocol::Pane, status::Status};
use rstest::{Context, rstest};

use super::{Rig, calls, header_rows_of};
use crate::{
    history::History,
    state::{
        App, Arrangement,
        fixtures::{agent, pane},
    },
    view::draw,
};

const OWN: &str = "block-own";

fn case_settings(ctx: &Context) -> Settings {
    let mut settings = Settings::clone_current();
    if let Some(desc) = ctx.description {
        settings.set_snapshot_suffix(desc);
    }
    settings
}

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
                .trim_end()
                .to_owned()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The rendered tab bar row, trimmed of trailing spaces.
fn tab_bar(rows: &[String]) -> &str {
    rows[header_rows_of(rows)].trim_end()
}

fn panes() -> Vec<Pane> {
    vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        pane(OWN, "work/shell", Status::Stopped, &["Fix checkout"]),
        pane("block-b", "beta/two", Status::Idle, &["Tune search"]),
    ]
}

/// The rows drawn after the daemon sends `read`, as the window merges it.
fn after_read(rig: &mut Rig, read: Facts) -> Vec<String> {
    rig.history.merge(read);
    rig.draw()
}

#[rstest]
#[case::rails(Arrangement::Rails)]
#[case::single(Arrangement::Single)]
fn a_stand_in_draws_its_own_pane_and_no_search(
    #[context]
    #[by_ref]
    ctx: &Context,
    #[case] arrangement: Arrangement,
) {
    let mut app = App::stand_in(OWN.to_owned());
    app.set_panes(panes());
    app.view.arrangement = arrangement;
    let text = screen(&mut app);
    case_settings(ctx).bind(|| assert_snapshot!(text));
}

#[test]
fn an_opened_pane_draws_under_opened_with_a_close_mark_and_resumes_only() {
    let mut app = App::new(None);
    app.cols = 100;
    app.set_panes(panes());
    let before = screen(&mut app);
    assert_snapshot!("opened_pane_before", before);
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    app.set_results(vec![Hit {
        agent: agent("old-0", "Old work"),
        snippet: None,
        prompts: 1,
    }]);
    app.on_key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
    app.moved = None;
    let session = screen(&mut app);
    assert_snapshot!("opened_pane_session", session);
    app.on_key(KeyEvent::new(KeyCode::Char('1'), KeyModifiers::NONE));
    // The move of focus is done.
    app.moved = None;
    let list = screen(&mut app);
    assert_snapshot!("opened_pane_list", list);
}

#[test]
fn the_full_app_points_to_the_search() {
    let mut app = App::new(None);
    app.set_panes(panes());
    assert!(screen(&mut app).contains("ctrl+f search every session"));
}

#[test]
fn a_tab_counts_the_whole_session_once_it_is_read() {
    let mut rig = Rig::new(300);
    rig.history.facts.activity_total = 2400;
    let rows = rig.draw();
    assert_snapshot!("tab_bar_whole_count", tab_bar(&rows));
    // The newest 300 are read and the start is not.
    let mut partial = calls(0..300, 300);
    partial.whole = false;
    rig.history = History::default();
    rig.history.merge(partial);
    let rows = rig.draw();
    assert_snapshot!("tab_bar_partial_count", tab_bar(&rows));
}

#[test]
fn a_read_of_the_newest_part_after_a_whole_one_keeps_the_whole_counts() {
    let mut rig = Rig::with(calls(0..300, 2400));
    let mut partial = calls(0..300, 785);
    partial.whole = false;
    let rows = after_read(&mut rig, partial);
    assert_snapshot!("tab_bar_partial_after_whole", tab_bar(&rows));
}

#[test]
fn a_rewrite_shows_the_part_read_with_a_plus_again() {
    let mut rig = Rig::with(calls(0..300, 2400));
    // The transcript was written again: its newest entries number lower.
    let mut partial = calls(0..100, 100);
    partial.whole = false;
    let rows = after_read(&mut rig, partial);
    assert_snapshot!("tab_bar_after_rewrite", tab_bar(&rows));
}
