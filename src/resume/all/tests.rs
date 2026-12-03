//! `rawr resume --all` against a fake Rex server, with the resume of a pane
//! stood in for by a closure.

use std::path::PathBuf;
use std::{env, fs, process};

use anyhow::bail;

use super::*;
use crate::resume::Place;
use crate::rex::fake::FakeServer;

const HANDSHAKE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/handshake.jsonl"
));
const LISTING: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/rex/resume-all-listing.jsonl"
));

const REX_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";
const UNPASTEABLE: &str = "the rawr binary's path has a character a shell could read as syntax";

/// Why `resume` refuses a pane that runs a program that is neither its own
/// shell nor a rawr window.
const OTHER_PROGRAM: &str =
    "the pane runs a program that is neither its own shell nor a rawr window";

/// The panes the listing holds, by block number: the newest session each
/// one's index lists.
const SESSIONS: [&str; 8] = [
    "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10",
    "1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11",
    "2b5e8c31-6daf-4042-9c73-4f8bae1d6022",
    "3c6f9d42-7eb0-4153-8d84-509cbf2e7133",
    "4d70ae53-8fc1-4264-9e95-61adc03f8244",
    "5e81bf64-90d2-4375-8fa6-72bed1409355",
    "6f92c075-a1e3-4486-90b7-83cfe2510466",
    "70a3d186-b2f4-4597-81c8-94d0f3621577",
];

fn block(number: usize) -> String {
    format!("block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0{number}")
}

/// A state folder of its own with one pane index for each block of the
/// listing, and one for a block the listing lacks. Every folder exists but
/// pane 3's. Pane 1 also lists an older session.
fn state(name: &str, folder: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("rawr-resume-all-{name}-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    for (number, session) in (1..).zip(SESSIONS).chain([(9, SESSIONS[0])]) {
        let cwd = if number == 3 {
            "/rawr-no-such-folder"
        } else {
            folder
        };
        let mut entries = vec![serde_json::json!({
            "session_id": session, "cwd": cwd, "transcript": "/work/t.jsonl",
        })];
        if number == 1 {
            entries.push(serde_json::json!({
                "session_id": "7a03d186-b2f4-4597-81c8-94d0f3621577", "cwd": cwd,
                "transcript": "/work/old.jsonl",
            }));
        }
        let index = serde_json::json!({ "entries": entries });
        fs::write(index_file(&dir, number), index.to_string()).unwrap();
    }
    dir
}

/// The index file of pane `number` in `state`.
fn index_file(state: &Path, number: usize) -> PathBuf {
    state.join(format!("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0{number}.json"))
}

fn row(number: usize, outcome: Fate, reason: Option<&str>) -> Row {
    Row {
        session: Some(SESSIONS[number - 1].to_owned()),
        block: block(number),
        outcome,
        reason: reason.map(str::to_owned),
    }
}

fn pane_resumed(session: &SessionId, block: &BlockId) -> Resumed {
    Resumed {
        session: session.to_string(),
        rex_session: REX_SESSION.to_owned(),
        block: block.rex_id(),
        into: Place::Pane,
    }
}

#[test]
fn every_pane_is_resumed_or_skipped_with_its_reason_and_one_failure_does_not_stop_the_rest() {
    let folder = env::temp_dir();
    let state = state("all", folder.to_str().unwrap());
    let live = HashSet::from([SESSIONS[1].to_owned()]);
    let server = FakeServer::start("resume-all", &[HANDSHAKE, LISTING]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let mut resumed = Vec::new();
    let rows = run(&mut client, &state, &live, |session, block| {
        resumed.push((session.to_string(), block.rex_id()));
        if session.as_str() == SESSIONS[3] {
            return Err(PaneOnlyRefused(OTHER_PROGRAM.to_owned()).into());
        }
        if session.as_str() == SESSIONS[4] {
            bail!("the Rex server refused the call");
        }
        if session.as_str() == SESSIONS[5] {
            bail!("claude could not start");
        }
        if session.as_str() == SESSIONS[6] {
            return Err(PaneOnlyRefused(
                "the pane's own shell left its prompt while rawr typed".to_owned(),
            )
            .into());
        }
        Ok(pane_resumed(session, block))
    })
    .unwrap();
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();

    assert_eq!(
        rows[..4],
        [
            row(1, Fate::Resumed, None),
            row(
                2,
                Fate::Skipped,
                Some("a running Claude has the session open")
            ),
            row(
                3,
                Fate::Skipped,
                Some("/rawr-no-such-folder no longer exists")
            ),
            row(4, Fate::Skipped, Some(OTHER_PROGRAM)),
        ]
    );
    assert_eq!(rows[4].outcome, Fate::Failed, "the server refused the call");
    assert!(rows[4].reason.is_some());
    assert_eq!(
        rows[5..],
        [
            row(6, Fate::Failed, Some("claude could not start")),
            row(
                7,
                Fate::Skipped,
                Some("the pane's own shell left its prompt while rawr typed")
            ),
            row(8, Fate::Resumed, None),
        ]
    );
    assert_eq!(rows.len(), 8, "a pane the server lacks has no row");
    assert!(rows.iter().any(Row::failed));
    assert_eq!(
        resumed,
        [1, 4, 5, 6, 7, 8].map(|number| (SESSIONS[number - 1].to_owned(), block(number)))
    );
}

#[test]
fn a_corrupt_index_is_a_failed_row_and_a_session_newest_in_two_panes_resumes_once() {
    let folder = env::temp_dir();
    let state = state("corrupt", folder.to_str().unwrap());
    fs::write(index_file(&state, 3), "{ not json").unwrap();
    // Pane 8's newest session is pane 6's.
    let index = serde_json::json!({ "entries": [{
        "session_id": SESSIONS[5], "cwd": folder, "transcript": "/work/t.jsonl",
    }] });
    fs::write(index_file(&state, 8), index.to_string()).unwrap();
    let live = HashSet::from([SESSIONS[1].to_owned()]);
    let server = FakeServer::start("resume-all-corrupt", &[HANDSHAKE, LISTING]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let mut resumed = Vec::new();
    let rows = run(&mut client, &state, &live, |session, block| {
        resumed.push((session.to_string(), block.rex_id()));
        Ok(pane_resumed(session, block))
    })
    .unwrap();
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();

    assert_eq!(rows.len(), 8, "a block whose ID is no block ID has no row");
    let outcomes: Vec<Fate> = rows.iter().map(|row| row.outcome).collect();
    assert_eq!(
        outcomes,
        [
            Fate::Resumed,
            Fate::Skipped,
            Fate::Failed,
            Fate::Resumed,
            Fate::Resumed,
            Fate::Resumed,
            Fate::Resumed,
            Fate::Skipped,
        ]
    );
    // The panes after the corrupt file are still tried, and pane 8 is not.
    assert_eq!(
        resumed,
        [1, 4, 5, 6, 7].map(|number| (SESSIONS[number - 1].to_owned(), block(number)))
    );
    assert_eq!(rows[2].session, None);
    assert_eq!(rows[2].block, block(3));
    assert!(rows[2].reason.as_deref().unwrap().contains("parse"));
    assert_eq!(
        rows[7],
        Row {
            session: Some(SESSIONS[5].to_owned()),
            block: block(8),
            outcome: Fate::Skipped,
            reason: Some("resumed in another pane by this run".to_owned()),
        }
    );
    assert_eq!(
        resumed
            .iter()
            .filter(|(session, _)| session == SESSIONS[5])
            .count(),
        1
    );
}

#[test]
fn a_failed_resume_leaves_the_same_session_its_second_pane() {
    let folder = env::temp_dir();
    let state = state("failed-first", folder.to_str().unwrap());
    // Pane 8's newest session is pane 6's.
    let index = serde_json::json!({ "entries": [{
        "session_id": SESSIONS[5], "cwd": folder, "transcript": "/work/t.jsonl",
    }] });
    fs::write(index_file(&state, 8), index.to_string()).unwrap();
    let live = HashSet::from([SESSIONS[1].to_owned()]);
    let server = FakeServer::start("resume-all-failed-first", &[HANDSHAKE, LISTING]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let mut tried = Vec::new();
    let rows = run(&mut client, &state, &live, |session, target| {
        tried.push(target.rex_id());
        if target.rex_id() == block(6) {
            bail!("claude could not start");
        }
        Ok(pane_resumed(session, target))
    })
    .unwrap();
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();

    assert_eq!(
        rows[5],
        row(6, Fate::Failed, Some("claude could not start"))
    );
    assert_eq!(rows[7].outcome, Fate::Resumed, "{:?}", rows[7]);
    assert_eq!(rows[7].block, block(8));
    assert_eq!(tried, [1, 4, 5, 6, 7, 8].map(block));
}

#[test]
fn only_a_pane_that_needs_the_typing_is_skipped_for_a_binary_path_rawr_cannot_paste() {
    let folder = env::temp_dir();
    let state = state("exe", folder.to_str().unwrap());
    let server = FakeServer::start("resume-all-exe", &[HANDSHAKE, LISTING]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let mut resumed = Vec::new();
    let rows = run(&mut client, &state, &HashSet::new(), |session, block| {
        resumed.push(block.rex_id());
        // Pane 4 has a shell at its prompt, which needs the line typed; the
        // other panes show a rawr window, which needs no path.
        if session.as_str() == SESSIONS[3] {
            return Err(PaneOnlyRefused(UNPASTEABLE.to_owned()).into());
        }
        Ok(pane_resumed(session, block))
    })
    .unwrap();
    drop(client);
    server.finish();
    fs::remove_dir_all(&state).unwrap();

    assert_eq!(rows.len(), 8);
    assert_eq!(rows[3], row(4, Fate::Skipped, Some(UNPASTEABLE)));
    assert_eq!(
        rows.iter()
            .filter(|row| row.outcome == Fate::Resumed)
            .count(),
        6
    );
    assert_eq!(resumed, [1, 2, 4, 5, 6, 7, 8].map(block));
    assert!(!rows.iter().any(Row::failed));
}

#[test]
fn the_rows_print_as_a_table_and_as_json_with_no_reason_when_there_is_none() {
    let rows = vec![
        row(1, Fate::Resumed, None),
        row(
            2,
            Fate::Skipped,
            Some("a running Claude has the session open"),
        ),
    ];
    let json = serde_json::to_value(&rows).unwrap();
    assert_eq!(json[0]["outcome"], "resumed");
    assert_eq!(json[0]["block"], block(1));
    assert!(json[0].get("reason").is_none());
    assert_eq!(json[1]["outcome"], "skipped");
    assert_eq!(json[1]["reason"], "a running Claude has the session open");
    let text = Document::new()
        .table(table(&rows))
        .render(RenderOptions::new(ColorMode::Never).width(200));
    for cell in [SESSIONS[0], "Resumed", "Skipped", "a running Claude has"] {
        assert!(text.contains(cell), "{cell} is missing from {text}");
    }
}
