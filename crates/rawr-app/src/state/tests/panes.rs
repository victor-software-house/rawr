use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseEvent, MouseEventKind};
use rawr_core::status::Status;
use rstest::rstest;

use super::{
    LEFT, OWN, key, listed_app, press_on, search_finds, selected_block, stand_in, three_panes,
};
use crate::state::{Action, App, Focus, Target, Under, fixtures::pane};

#[test]
fn enter_on_a_result_a_pane_lists_selects_its_pane_and_session() {
    let mut app = listed_app();
    search_finds(&mut app, &["block-b-1"]);
    let action = app.on_key(key(KeyCode::Enter));
    assert!(matches!(action, Action::None), "{action:?}");
    assert_eq!(selected_block(&app), "block-b");
    assert_eq!(app.view.session, 1);
    assert_eq!(app.view.focus, Focus::Session);
    assert!(app.view.query.is_empty() && app.results.is_empty());
}

#[test]
fn a_pane_asked_for_earlier_does_not_pull_the_choice_away() {
    let mut app = listed_app();
    app.want = Some("block-a".to_owned());
    search_finds(&mut app, &["block-b-1"]);
    app.on_key(key(KeyCode::Enter));
    app.set_panes(vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        pane(
            "block-b",
            "beta/two",
            Status::Idle,
            &["Tune search", "Add coupons"],
        ),
    ]);
    assert_eq!(selected_block(&app), "block-b");
    assert_eq!(app.view.session, 1);
}

#[test]
fn a_click_on_a_result_that_is_not_selected_chooses_it() {
    let mut app = listed_app();
    search_finds(&mut app, &["block-a-0", "block-b-0"]);
    let action = press_on(&mut app, Target::Result(1));
    assert!(matches!(action, Action::None), "{action:?}");
    assert_eq!(selected_block(&app), "block-b");
    assert_eq!(app.view.session, 0);
    assert_ne!(app.view.focus, Focus::Search);
}

#[test]
fn a_result_no_pane_lists_opens_first_in_the_list_and_selected() {
    let mut app = listed_app();
    search_finds(&mut app, &["old-0"]);
    let action = press_on(&mut app, Target::Result(0));
    assert!(matches!(action, Action::None), "{action:?}");
    assert_eq!(app.panes.len(), 4);
    assert_eq!(app.pane, 0);
    let opened = &app.panes[0];
    assert!(opened.opened && opened.closed);
    assert_eq!(opened.block_id, "opened:old-0");
    assert_eq!(opened.sessions.len(), 1);
    assert_eq!(app.view.session, 0);
    assert_eq!(app.view.focus, Focus::Session);
    assert_eq!(
        app.current().map(|agent| agent.session_id.as_str()),
        Some("old-0")
    );
}

#[test]
fn choosing_an_opened_session_twice_leaves_one_opened_pane() {
    let mut app = listed_app();
    for _ in 0..2 {
        search_finds(&mut app, &["old-0"]);
        app.on_key(key(KeyCode::Enter));
    }
    assert_eq!(app.panes.iter().filter(|pane| pane.opened).count(), 1);
    assert_eq!(app.panes.len(), 4);
    assert_eq!(selected_block(&app), "opened:old-0");
}

#[test]
fn x_closes_the_selected_opened_pane_and_selects_the_first_pane() {
    let mut app = listed_app();
    search_finds(&mut app, &["old-0"]);
    app.on_key(key(KeyCode::Enter));
    app.on_key(key(KeyCode::Char('x')));
    assert!(app.panes.iter().all(|pane| !pane.opened));
    assert_eq!(app.panes.len(), 3);
    assert_eq!(app.pane, 0);
    assert_eq!(selected_block(&app), "block-a");
    // A pane Rex lists has no close.
    app.on_key(key(KeyCode::Char('x')));
    assert_eq!(app.panes.len(), 3);
}

#[test]
fn a_click_on_the_close_mark_closes_the_opened_pane() {
    let mut app = listed_app();
    search_finds(&mut app, &["old-0"]);
    app.on_key(key(KeyCode::Enter));
    let action = press_on(&mut app, Target::Close(0));
    assert!(matches!(action, Action::None), "{action:?}");
    assert!(app.panes.iter().all(|pane| !pane.opened));
    assert_eq!(selected_block(&app), "block-a");
}

#[test]
fn a_daemon_pane_that_comes_to_list_an_opened_session_replaces_it() {
    let mut app = listed_app();
    search_finds(&mut app, &["old-0"]);
    app.on_key(key(KeyCode::Enter));
    let mut panes = three_panes(&["Fix checkout"]);
    panes.push(pane("old", "gamma/three", Status::Working, &["Old work"]));
    app.set_panes(panes);
    assert!(app.panes.iter().all(|pane| !pane.opened));
    assert_eq!(selected_block(&app), "old");
    assert_eq!(app.view.session, 0);
}

#[test]
fn a_stand_in_lists_only_its_own_pane() {
    let app = stand_in(&["Fix checkout"]);
    let blocks: Vec<&str> = app
        .panes
        .iter()
        .map(|pane| pane.block_id.as_str())
        .collect();
    assert_eq!(blocks, [OWN]);
}

#[test]
fn a_full_app_lists_every_pane() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    assert_eq!(app.panes.len(), 3);
}

#[test]
fn a_stand_in_opens_on_the_sessions_only_when_the_pane_lists_them() {
    assert_eq!(stand_in(&["Fix checkout"]).view.focus, Focus::Session);
    assert_eq!(
        stand_in(&["Fix checkout", "Add coupons"]).view.focus,
        Focus::Sessions
    );
}

#[rstest]
fn no_key_takes_a_stand_in_to_the_panes_or_the_search(
    #[values(
        /// single_session
        &["Fix checkout"][..],
        /// multiple_sessions
        &["Fix checkout", "Add coupons"][..],
    )]
    titles: &[&str],
    #[values(
        /// one
        key(KeyCode::Char('1')),
        /// h
        key(KeyCode::Char('h')),
        /// left
        key(KeyCode::Left),
        /// backspace
        key(KeyCode::Backspace),
        /// tab
        key(KeyCode::Tab),
        /// backtab
        key(KeyCode::BackTab),
        /// two
        key(KeyCode::Char('2')),
        /// g
        key(KeyCode::Char('g')),
        /// enter
        key(KeyCode::Enter),
        /// ctrl_f
        KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL),
    )]
    press: KeyEvent,
) {
    let mut app = stand_in(titles);
    let action = app.on_key(press);
    assert!(
        !matches!(
            action,
            Action::GoTo {
                session_id: _,
                block_id: _,
            } | Action::Search
        ),
        "{press:?} asked for {action:?}"
    );
    assert!(
        matches!(app.view.focus, Focus::Sessions | Focus::Session),
        "{press:?} moved focus to {:?}",
        app.view.focus
    );
}

#[test]
fn the_same_keys_reach_the_panes_in_the_full_app() {
    let mut app = App::new(None);
    app.set_panes(three_panes(&["Fix checkout"]));
    app.on_key(key(KeyCode::Char('1')));
    assert_eq!(app.view.focus, Focus::Panes);
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    assert_eq!(app.view.focus, Focus::Search);
}

#[test]
fn a_click_on_the_search_or_a_paste_leaves_a_stand_in_as_it_was() {
    let mut app = stand_in(&["Fix checkout"]);
    let click = MouseEvent {
        kind: MouseEventKind::Down(LEFT),
        column: 3,
        row: 3,
        modifiers: KeyModifiers::NONE,
    };
    let under = Under {
        target: Some(Target::Search),
        ..Under::default()
    };
    assert_eq!(app.on_mouse(click, under), Action::None);
    assert_eq!(app.on_paste("coupons"), Action::None);
    assert_eq!(app.view.focus, Focus::Session);
    assert_eq!(app.view.query, "");
}

#[test]
fn a_paste_goes_into_a_stand_ins_active_filter() {
    let mut app = stand_in(&["Fix checkout", "Add coupons"]);
    app.on_key(key(KeyCode::Char('/')));
    app.on_paste("coupons");
    assert_eq!(app.filter(Focus::Sessions), "coupons");
    assert_eq!(app.view.query, "");
}

#[test]
fn esc_clears_a_stand_ins_filter_and_then_quits() {
    let mut app = stand_in(&["Fix checkout", "Add coupons"]);
    for press in [KeyCode::Char('/'), KeyCode::Char('a'), KeyCode::Enter] {
        app.on_key(key(press));
    }
    assert_eq!(app.filter(Focus::Sessions), "a");
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::None);
    assert_eq!(app.filter(Focus::Sessions), "");
    assert_eq!(app.on_key(key(KeyCode::Esc)), Action::Quit);
}

#[test]
fn suspend_action_handles_draft_refusal_and_confirmed_force() {
    let mut app = App::new(None);
    app.set_panes(vec![
        pane("block-idle", "work/idle", Status::Idle, &["Fix lint"]),
        pane("block-stopped", "work/stopped", Status::Stopped, &["Old"]),
    ]);
    app.view.focus = Focus::Panes;

    // First `s` requests non-forced suspend of the selected live pane.
    assert_eq!(
        app.on_key(key(KeyCode::Char('s'))),
        Action::Suspend {
            block_id: "block-idle".to_owned(),
            force: false,
        }
    );

    // Daemon reports an unsent draft: notice explains how to force.
    app.note_suspend_draft(
        "block-idle".to_owned(),
        "pane block-idle has an unsent prompt draft",
    );
    assert_eq!(
        app.notice.as_deref(),
        Some("pane block-idle has an unsent prompt draft; press s again to force suspend")
    );

    // Confirming with a second `s` sends `force: true` and clears pending
    // force.
    assert_eq!(
        app.on_key(key(KeyCode::Char('s'))),
        Action::Suspend {
            block_id: "block-idle".to_owned(),
            force: true,
        }
    );
    assert_eq!(
        app.on_key(key(KeyCode::Char('s'))),
        Action::Suspend {
            block_id: "block-idle".to_owned(),
            force: false,
        }
    );

    // Pressing another key cancels pending forced confirmation.
    app.note_suspend_draft("block-idle".to_owned(), "unsent draft");
    let _ = app.on_key(key(KeyCode::Char('j')));
    assert_eq!(app.on_key(key(KeyCode::Char('s'))), Action::None);
}
