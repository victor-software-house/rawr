use indoc::indoc;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use rawr_core::{catalog::Hit, session::UNTITLED, status::Status};
use rstest::rstest;

use super::{key, listed_app, search_finds, selected_block};
use crate::state::{
    Action, App, Arrangement, Focus, Tab,
    fixtures::{agent, pane},
};

fn ctrl(ch: char) -> KeyEvent {
    KeyEvent::new(KeyCode::Char(ch), KeyModifiers::CONTROL)
}

fn press_all(app: &mut App, keys: &[KeyCode]) -> Vec<Action> {
    keys.iter().map(|&code| app.on_key(key(code))).collect()
}

#[test]
fn ctrl_shortcuts_quit_toggle_arrangement_and_open_search() {
    let mut app = listed_app();
    app.cols = 120;

    // Key release events are ignored.
    let mut release = key(KeyCode::Char('q'));
    release.kind = KeyEventKind::Release;
    assert_eq!(app.on_key(release), Action::None);

    // Ctrl+C quits.
    assert_eq!(app.on_key(ctrl('c')), Action::Quit);

    // Ctrl+L toggles Rails <-> Single and begins a layout transition.
    assert_eq!(app.view.arrangement, Arrangement::Rails);
    assert_eq!(app.on_key(ctrl('l')), Action::None);
    assert_eq!(app.view.arrangement, Arrangement::Single);
    assert!(app.moved.is_some());
    assert_eq!(app.on_key(ctrl('l')), Action::None);
    assert_eq!(app.view.arrangement, Arrangement::Rails);

    // Ctrl+F opens search and remembers `back`; pressing it again stays in
    // search.
    app.view.focus = Focus::Panes;
    assert_eq!(app.on_key(ctrl('f')), Action::Search);
    assert_eq!(app.view.focus, Focus::Search);
    assert_eq!(app.on_key(ctrl('f')), Action::Search);
    assert_eq!(app.view.focus, Focus::Search);
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::None);
    assert_eq!(app.view.focus, Focus::Panes);
}

#[test]
fn help_overlay_opens_on_question_mark_and_dismisses_on_any_key() {
    let mut app = listed_app();
    assert!(!app.help);
    assert_eq!(app.on_key(key(KeyCode::Char('?'))), Action::None);
    assert!(app.help);
    // Any key closes help without quitting.
    assert_eq!(app.on_key(key(KeyCode::Char('q'))), Action::None);
    assert!(!app.help);
    // Once help is closed, `q` quits.
    assert_eq!(app.on_key(key(KeyCode::Char('q'))), Action::Quit);
}

#[test]
fn esc_clears_column_filters_then_returns_to_panes_then_quits() {
    let mut app = listed_app();
    app.view.focus = Focus::Session;
    *app.filter_mut(Focus::Session) = "read".to_owned();
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::None);
    assert_eq!(app.filter(Focus::Session), "");
    assert_eq!(app.view.focus, Focus::Session);

    // Without a filter in Session, Esc focuses Panes.
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::None);
    assert_eq!(app.view.focus, Focus::Panes);

    // With a Panes filter, Esc clears it first; a second Esc quits.
    *app.filter_mut(Focus::Panes) = "alpha".to_owned();
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::None);
    assert_eq!(app.filter(Focus::Panes), "");
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::Quit);
}

#[test]
fn tab_backtab_arrows_and_brackets_walk_columns_and_session_tabs() {
    let mut app = listed_app();
    // Select `block-b` (Idle, rank 4 -> index 1), which lists two sessions.
    app.pane = 1;
    assert_eq!(selected_block(&app), "block-b");
    app.view.focus = Focus::Panes;

    assert_eq!(app.on_key(key(KeyCode::Tab)), Action::None);
    assert_eq!(app.view.focus, Focus::Sessions);
    // Down/Up step through sessions in Focus::Sessions.
    assert_eq!(app.on_key(key(KeyCode::Down)), Action::None);
    assert_eq!(app.view.session, 1);
    assert_eq!(app.on_key(key(KeyCode::Up)), Action::None);
    assert_eq!(app.view.session, 0);
    // Enter in Focus::Sessions moves focus into Focus::Session.
    assert_eq!(app.on_key(key(KeyCode::Enter)), Action::None);
    assert_eq!(app.view.focus, Focus::Session);

    // BackTab walks back Session -> Sessions -> Panes.
    assert_eq!(app.on_key(key(KeyCode::BackTab)), Action::None);
    assert_eq!(app.view.focus, Focus::Sessions);
    assert_eq!(app.on_key(key(KeyCode::BackTab)), Action::None);
    assert_eq!(app.view.focus, Focus::Panes);

    // Enter in Focus::Panes requests GoTo; `2` focuses Session.
    assert_eq!(
        app.on_key(key(KeyCode::Enter)),
        Action::GoTo {
            session_id: "main".to_owned(),
            block_id: "block-b".to_owned(),
        }
    );
    assert_eq!(app.on_key(key(KeyCode::Char('2'))), Action::None);
    assert_eq!(app.view.focus, Focus::Session);
    assert_eq!(app.view.tab, Tab::Overview);

    // Right / `l` advance tabs up to Files and stop there.
    let forward: Vec<Tab> = (0..4)
        .map(|_| {
            assert_eq!(app.on_key(key(KeyCode::Right)), Action::None);
            app.view.tab
        })
        .collect();
    assert_eq!(
        forward,
        [Tab::Prompts, Tab::Activity, Tab::Files, Tab::Files]
    );
    // Left / `h` step back down to Overview, then move focus to Panes.
    let backward: Vec<Tab> = (0..3)
        .map(|_| {
            assert_eq!(app.on_key(key(KeyCode::Left)), Action::None);
            app.view.tab
        })
        .collect();
    assert_eq!(backward, [Tab::Activity, Tab::Prompts, Tab::Overview]);
    assert_eq!(app.on_key(key(KeyCode::Left)), Action::None);
    assert_eq!(app.view.focus, Focus::Panes);

    // `[` and `]` wrap tabs in Focus::Session.
    app.view.focus = Focus::Session;
    assert_eq!(app.on_key(key(KeyCode::Char('['))), Action::None);
    assert_eq!(app.view.tab, Tab::Files);
    assert_eq!(app.on_key(key(KeyCode::Char(']'))), Action::None);
    assert_eq!(app.view.tab, Tab::Overview);

    // `r` and Enter in Focus::Session resume the selected session; `g` goes to
    // pane.
    assert!(matches!(
        app.on_key(key(KeyCode::Char('r'))),
        Action::Resume(_)
    ));
    assert!(matches!(app.on_key(key(KeyCode::Enter)), Action::Resume(_)));
    assert_eq!(
        app.on_key(key(KeyCode::Char('g'))),
        Action::GoTo {
            session_id: "main".to_owned(),
            block_id: "block-b".to_owned(),
        }
    );
}

#[test]
fn filter_mode_edits_steps_reselects_visible_and_escapes() {
    let mut app = listed_app();
    app.view.focus = Focus::Panes;
    app.pane = 0;

    // Enter filter mode, type "beta" (hiding `block-a` so selection moves to
    // `block-b`), then backspace one char.
    let actions = press_all(
        &mut app,
        &[
            KeyCode::Char('/'),
            KeyCode::Char('b'),
            KeyCode::Char('e'),
            KeyCode::Char('t'),
            KeyCode::Char('a'),
            KeyCode::Char('z'),
            KeyCode::Backspace,
            KeyCode::Left,
        ],
    );
    assert!(actions.iter().all(|action| *action == Action::None));
    assert!(app.filtering);
    assert_eq!(app.filter(Focus::Panes), "beta");
    assert_eq!(selected_block(&app), "block-b");

    // Down exits filter mode and keeps the filter active.
    assert_eq!(app.on_key(key(KeyCode::Down)), Action::None);
    assert!(!app.filtering);
    assert_eq!(app.filter(Focus::Panes), "beta");

    // Re-enter filter mode and press Esc to clear and exit.
    assert_eq!(app.on_key(key(KeyCode::Char('/'))), Action::None);
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::None);
    assert!(!app.filtering);
    assert_eq!(app.filter(Focus::Panes), "");

    // Session filter hiding current session moves selection onto first visible
    // match.
    app.pane = 1;
    assert_eq!(selected_block(&app), "block-b");
    app.view.focus = Focus::Sessions;
    app.view.session = 0;
    assert_eq!(app.on_key(key(KeyCode::Char('/'))), Action::None);
    assert_eq!(app.on_paste("coupons"), Action::None);
    assert_eq!(app.view.session, 1);
}

#[rstest]
#[case::char_input(KeyCode::Char('x'), "hello beamx", &Action::Search)]
#[case::backspace(KeyCode::Backspace, "hello bea", &Action::Search)]
#[case::ignored_left(KeyCode::Left, "hello beam", &Action::None)]
fn search_mode_edits_query_and_ignores_unrelated_keys(
    #[case] press: KeyCode,
    #[case] expected_query: &str,
    #[case] expected_action: &Action,
) {
    let mut app = listed_app();
    // Pasting outside filter mode opens search and normalizes whitespace.
    let pasted = indoc! {"
        hello
        beam"};
    assert_eq!(app.on_paste(pasted), Action::Search);
    assert_eq!(app.view.focus, Focus::Search);
    assert_eq!(app.view.query, "hello beam");
    assert_eq!(&app.on_key(key(press)), expected_action);
    assert_eq!(app.view.query, expected_query);
}

#[test]
fn search_mode_steps_results_and_deduplicates_deep_hits() {
    let mut app = listed_app();
    search_finds(&mut app, &["block-a-0", "block-b-0"]);
    assert_eq!(app.result, 0);
    assert_eq!(app.on_key(key(KeyCode::Down)), Action::None);
    assert_eq!(app.result, 1);
    assert_eq!(app.on_key(key(KeyCode::Up)), Action::None);
    assert_eq!(app.result, 0);

    app.add_results(
        vec![
            Hit {
                agent: agent("block-a-0", "Duplicate"),
                snippet: None,
                prompts: 1,
            },
            Hit {
                agent: agent("extra-0", "Deep hit"),
                snippet: Some("matched line".to_owned()),
                prompts: 2,
            },
        ],
        (1, 4),
    );
    assert_eq!(app.results.len(), 3);
    assert!(app.deep);
    assert_eq!(app.read, (1, 4));
}

#[test]
fn choosing_a_filtered_or_scratch_result_clears_hiding_filters() {
    let mut scratch = agent("block-b-2", UNTITLED);
    scratch.cwd = "/tmp/scratch-work".to_owned();
    let mut b = pane(
        "block-b",
        "beta/two",
        Status::Idle,
        &["Tune search", "Add coupons"],
    );
    b.sessions.push((scratch, false));
    let mut app = App::new(None);
    app.set_panes(vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        b,
    ]);
    // Hide `block-b` in Panes and hide session 2 via both Sessions filter and
    // `show_scratch`.
    *app.filter_mut(Focus::Panes) = "alpha".to_owned();
    *app.filter_mut(Focus::Sessions) = "coupons".to_owned();
    assert!(!app.view.show_scratch);

    search_finds(&mut app, &["block-b-2"]);
    assert_eq!(app.on_key(key(KeyCode::Enter)), Action::None);
    assert_eq!(selected_block(&app), "block-b");
    assert_eq!(app.view.session, 2);
    assert_eq!(app.filter(Focus::Panes), "");
    assert_eq!(app.filter(Focus::Sessions), "");
    assert!(app.view.show_scratch);
}
