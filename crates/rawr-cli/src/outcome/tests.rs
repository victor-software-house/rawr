use ctl_core::{
    document::Block,
    prelude::{Present, Text},
};
use ctl_fixture::fixtures;
use rawr_core::{setup::Change, status::sessions::Recorded};
use rawr_daemon::{
    resume::all::{Fate as ResumeFate, Row as ResumeAllRow},
    suspend::{Fate as SuspendFate, Row as SuspendRow},
};
use rstest::rstest;

use super::Outcome;
use crate::{search, show};

const SESSION_ID: &str = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
const SHOP_ID: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";
const BLOCK_ID: &str = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01";

#[rstest]
#[case::added(
    Change::Added,
    "Added the `rawr record` hook to /work/.claude/settings.json"
)]
#[case::would_add(
    Change::WouldAdd,
    "Would add the `rawr record` hook to /work/.claude/settings.json"
)]
#[case::unchanged(
    Change::Unchanged,
    "/work/.claude/settings.json already runs `rawr record`"
)]
fn setup_outcome_presents_expected_message(#[case] change: Change, #[case] expected: &str) {
    let outcome = Outcome::Setup {
        change,
        path: "/work/.claude/settings.json".to_owned(),
    };
    assert_eq!(
        outcome.present().blocks(),
        [Block::Verbatim(expected.to_owned())]
    );
    assert_eq!(outcome.exit_code(), 0);
}

#[rstest]
#[case::added(
    Change::Added,
    "Wrote the rawr actions to /work/rex/rawr.lua, which /work/rex/init.lua requires"
)]
#[case::would_add(
    Change::WouldAdd,
    "Would write the rawr actions to /work/rex/rawr.lua and require them from /work/rex/init.lua"
)]
#[case::unchanged(
    Change::Unchanged,
    "/work/rex/rawr.lua is current, and /work/rex/init.lua requires it"
)]
fn rex_setup_outcome_presents_expected_message(#[case] change: Change, #[case] expected: &str) {
    let outcome = Outcome::RexSetup {
        change,
        module: "/work/rex/rawr.lua".to_owned(),
        init: "/work/rex/init.lua".to_owned(),
    };
    assert_eq!(
        outcome.present().blocks(),
        [Block::Verbatim(expected.to_owned())]
    );
    assert_eq!(outcome.exit_code(), 0);
}

#[rstest]
#[case::suspended(
    SuspendFate::Suspended,
    None,
    format!("Suspended {SESSION_ID} in pane {BLOCK_ID}")
)]
#[case::would_suspend(
    SuspendFate::WouldSuspend,
    None,
    format!("Would suspend {SESSION_ID} in pane {BLOCK_ID}")
)]
#[case::skipped(
    SuspendFate::Skipped,
    Some("unsent prompt draft"),
    format!("Skipped {SESSION_ID} in pane {BLOCK_ID}: unsent prompt draft")
)]
fn suspended_outcome_presents_summary_line(
    #[case] fate: SuspendFate,
    #[case] reason: Option<&str>,
    #[case] expected: String,
) {
    let outcome = Outcome::Suspended(SuspendRow {
        block: BLOCK_ID.to_owned(),
        session: SESSION_ID.to_owned(),
        title: "Fix checkout".to_owned(),
        idle_secs: Some(3600),
        outcome: fate,
        reason: reason.map(str::to_owned),
    });
    assert_eq!(outcome.present().blocks(), [Block::Verbatim(expected)]);
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn suspended_idle_outcome_presents_table_or_empty_document() {
    let empty = Outcome::SuspendedIdle { panes: Vec::new() };
    assert!(empty.present().is_empty());
    assert_eq!(empty.exit_code(), 0);

    let outcome = Outcome::SuspendedIdle {
        panes: vec![SuspendRow {
            block: BLOCK_ID.to_owned(),
            session: SESSION_ID.to_owned(),
            title: "Fix checkout".to_owned(),
            idle_secs: Some(7200),
            outcome: SuspendFate::WouldSuspend,
            reason: None,
        }],
    };
    let doc = outcome.present();
    let [Block::Table(table)] = doc.blocks() else {
        panic!("expected table block for SuspendedIdle");
    };
    let headers: Vec<String> = table.headers().iter().map(Text::plain_text).collect();
    assert_eq!(headers, ["Session", "Block", "Idle", "Outcome", "Reason"]);
    assert_eq!(table.rows().len(), 1);
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn resumed_all_outcome_presents_table_and_reports_failures() {
    let empty = Outcome::ResumedAll { panes: Vec::new() };
    assert!(empty.present().is_empty());
    assert_eq!(empty.exit_code(), 0);

    let outcome = Outcome::ResumedAll {
        panes: vec![
            ResumeAllRow {
                session: Some(SESSION_ID.to_owned()),
                block: BLOCK_ID.to_owned(),
                outcome: ResumeFate::Resumed,
                reason: None,
            },
            ResumeAllRow {
                session: None,
                block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02".to_owned(),
                outcome: ResumeFate::Failed,
                reason: Some("index unreadable".to_owned()),
            },
        ],
    };
    let doc = outcome.present();
    let [Block::Table(table)] = doc.blocks() else {
        panic!("expected table block for ResumedAll");
    };
    assert_eq!(table.rows().len(), 2);
    assert_eq!(outcome.exit_code(), 1);
}

#[test]
fn sessions_and_status_outcomes_present_tables_or_empty_documents() {
    assert!(Outcome::Status { panes: Vec::new() }.present().is_empty());
    assert!(
        Outcome::Sessions {
            sessions: Vec::new()
        }
        .present()
        .is_empty()
    );

    let sessions = Outcome::Sessions {
        sessions: vec![Recorded {
            session: SESSION_ID.to_owned(),
            block: BLOCK_ID.to_owned(),
            transcript: "/work/claude/projects/-work-shop/session.jsonl".to_owned(),
        }],
    };
    let doc = sessions.present();
    let [Block::Table(table)] = doc.blocks() else {
        panic!("expected table block for Sessions");
    };
    assert_eq!(table.rows().len(), 1);
    assert_eq!(sessions.exit_code(), 0);
}

#[test]
fn search_and_show_outcomes_present_their_documents() {
    let matches = search::run(
        fixtures!("claude").path(),
        fixtures!("state").path(),
        &["coupon".to_owned()],
        None,
    )
    .expect("fixture search succeeds");
    let search_outcome = Outcome::Search { matches };
    let search_doc = search_outcome.present();
    let [Block::Table(table)] = search_doc.blocks() else {
        panic!("expected table block for Search");
    };
    assert_eq!(table.rows().len(), 1);
    assert_eq!(search_outcome.exit_code(), 0);

    let panel = show::run(
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &SHOP_ID.parse().expect("valid uuid"),
    )
    .expect("fixture show succeeds");
    let show_outcome = Outcome::Show(Box::new(panel));
    let show_doc = show_outcome.present();
    assert!(matches!(show_doc.blocks().first(), Some(Block::Heading(_))));
    assert_eq!(show_outcome.exit_code(), 0);
}
