use std::env;
use std::path::Path;

use ctl_core::prelude::*;
use rawr_core::status::sessions::{Recorded, recorded};

use crate::present::sessions_table as table;

fn entry(session: &str, block: &str, folder: &str) -> Recorded {
    Recorded {
        session: session.to_owned(),
        block: format!("block:{block}"),
        transcript: format!("/work/claude/projects/{folder}/{session}.jsonl"),
    }
}

fn fixture() -> Vec<Recorded> {
    vec![
        entry(
            "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10",
            "0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01",
            "-work-shop",
        ),
        entry(
            "1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11",
            "0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01",
            "-work-shop",
        ),
        entry(
            "2b5e8c31-6daf-4042-9c73-4f8bae1d6022",
            "0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02",
            "-work-notes",
        ),
    ]
}

#[test]
fn every_session_of_every_pane_is_listed_newest_first_from_the_files_alone() {
    let state = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/state");
    assert_eq!(recorded(&state).unwrap(), fixture());
}

#[test]
fn a_missing_state_folder_lists_nothing() {
    let state = env::temp_dir().join("rawr-sessions-no-such-folder");
    assert_eq!(recorded(&state).unwrap(), []);
}

#[test]
fn the_transcript_is_a_hyperlink_where_colour_is_forced() {
    let sessions = fixture();
    let text = Document::new()
        .table(table(&sessions))
        .render(RenderOptions::new(ColorMode::Always).width(300));
    let transcript = &sessions[2].transcript;
    let link = format!("file://{transcript}");
    assert!(
        text.contains(&format!(
            "\u{1b}]8;;{link}\u{1b}\\{transcript}\u{1b}]8;;\u{1b}\\"
        )),
        "{text:?}"
    );
}

#[test]
fn the_sessions_print_as_a_table_and_as_json() {
    let sessions = fixture();
    let json = serde_json::to_value(&sessions).unwrap();
    assert_eq!(json[2]["session"], "2b5e8c31-6daf-4042-9c73-4f8bae1d6022");
    assert_eq!(
        json[2]["block"],
        "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02"
    );
    assert_eq!(
        json[2]["transcript"],
        "/work/claude/projects/-work-notes/2b5e8c31-6daf-4042-9c73-4f8bae1d6022.jsonl"
    );
    let text = Document::new()
        .table(table(&sessions))
        .render(RenderOptions::new(ColorMode::Never).width(300));
    for session in &sessions {
        assert!(
            text.contains(&session.session),
            "{} is missing",
            session.session
        );
    }
}
