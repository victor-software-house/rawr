use std::fs::File;

use ctl_fixture::{fixtures, suite};
use rstest::rstest;

use super::*;

fn entry(id: &str) -> Entry {
    Entry {
        session_id: id.to_owned(),
        cwd: PathBuf::from("/tmp"),
        transcript: PathBuf::from(format!("/tmp/{id}.jsonl")),
        recorded_at: 0,
        transcript_seen: false,
    }
}

/// An entry recorded at `recorded_at` whose transcript is `transcript`.
fn recorded(id: &str, transcript: &Path, recorded_at: u64) -> Entry {
    Entry {
        transcript: transcript.to_owned(),
        recorded_at,
        ..entry(id)
    }
}

fn ids(pane: &PaneIndex) -> Vec<&str> {
    pane.entries()
        .iter()
        .map(|e| e.session_id.as_str())
        .collect()
}

const HOUR: u64 = 60 * 60;
const NOW: u64 = 1_800_000_000;

#[test]
fn block_id_accepts_rex_ids() {
    let block = BlockId::try_new("block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08").unwrap();
    assert_eq!(
        block.file_name(),
        "0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08.json"
    );
}

#[test]
fn block_id_takes_the_prefix_as_optional() {
    assert_eq!(
        BlockId::try_new("0190f3a2-7c41").unwrap(),
        BlockId::try_new("block:0190f3a2-7c41").unwrap()
    );
}

#[rstest]
#[case::prefixed_traversal("block:../../etc")]
#[case::traversal("../../etc")]
#[case::empty_suffix("block:")]
#[case::empty("")]
fn block_id_refuses_paths(#[case] raw: &str) {
    let error = BlockId::try_new(raw).expect_err("invalid block id is refused");
    assert_eq!(error.to_string(), format!("not a Rex block id: {raw}"));
}

#[test]
fn hook_input_converts_into_an_entry() {
    let raw = r#"{"session_id":"s1","transcript_path":"/work/s1.jsonl","cwd":"/work/shop","hook_event_name":"SessionStart"}"#;
    let input: HookInput = serde_json::from_str(raw).unwrap();
    assert_eq!(
        input.into_entry(NOW),
        Entry {
            session_id: "s1".to_owned(),
            cwd: PathBuf::from("/work/shop"),
            transcript: PathBuf::from("/work/s1.jsonl"),
            recorded_at: NOW,
            transcript_seen: false,
        }
    );
}

#[test]
fn add_moves_a_session_first_and_keeps_five() {
    let mut pane = PaneIndex::default();
    for id in ["a", "b", "c", "d", "e", "f"] {
        pane.add(entry(id), 5);
    }
    pane.add(entry("c"), 5);
    assert_eq!(ids(&pane), ["c", "f", "e", "d", "b"]);
}

#[test]
fn re_adding_a_seen_session_keeps_it_seen() {
    let path = PathBuf::from("/tmp/s1.jsonl");
    let mut pane = PaneIndex::default();
    let mut seen = recorded("s1", &path, NOW - 60);
    seen.transcript_seen = true;
    pane.add(seen, 5);

    pane.add(recorded("s1", &path, NOW), 5);
    assert_eq!(ids(&pane), ["s1"]);
    assert!(pane.entries()[0].transcript_seen);
    assert_eq!(pane.entries()[0].recorded_at, NOW);

    pane.add(recorded("s1", Path::new("/tmp/moved.jsonl"), NOW), 5);
    assert!(!pane.entries()[0].transcript_seen);
}

#[test]
fn a_smaller_bound_drops_the_oldest() {
    let mut pane = PaneIndex::default();
    for id in ["a", "b", "c", "d", "e"] {
        pane.add(entry(id), 4);
    }
    assert_eq!(ids(&pane), ["e", "d", "c", "b"]);
}

#[test]
fn a_file_written_before_the_new_fields_still_loads() {
    let dir = fixtures!("index/legacy");
    let block = BlockId::try_new("block:0190f3a2-7c41").unwrap();
    let pane = PaneIndex::load(dir.path(), &block).unwrap();
    assert_eq!(ids(&pane), ["s1"]);
    assert_eq!(pane.entries()[0].recorded_at, 0);
    assert!(!pane.entries()[0].transcript_seen);
}

#[test]
fn a_swept_transcript_is_dropped() {
    let suite = suite!();
    let root = suite.scenario("swept");
    let path = root.file("6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33.jsonl", "{}\n");
    let mut pane = PaneIndex::default();
    pane.add(
        recorded("6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33", &path, NOW),
        5,
    );
    pane.prune_missing(NOW);
    assert!(pane.entries()[0].transcript_seen);

    root.remove("6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33.jsonl");
    pane.prune_missing(NOW);
    assert_eq!(pane.entries(), []);
}

#[test]
fn a_session_just_started_stays() {
    let suite = suite!();
    let root = suite.scenario("just-started");
    let path = root.join("s1.jsonl");
    let mut pane = PaneIndex::default();
    pane.add(recorded("s1", &path, NOW - 60), 5);
    pane.prune_missing(NOW);
    assert_eq!(ids(&pane), ["s1"]);
    assert!(!pane.entries()[0].transcript_seen);
}

#[test]
fn a_session_never_used_goes_after_a_day() {
    let suite = suite!();
    let root = suite.scenario("never-used");
    let path = root.join("s1.jsonl");
    let mut pane = PaneIndex::default();
    pane.add(recorded("s1", &path, NOW - 24 * HOUR), 5);
    pane.prune_missing(NOW);
    assert_eq!(ids(&pane), ["s1"], "24 hours exactly is not more than 24");

    pane.prune_missing(NOW + 1);
    assert_eq!(pane.entries(), []);

    pane.add(recorded("s2", &path, NOW - 25 * HOUR), 5);
    pane.prune_missing(NOW);
    assert_eq!(pane.entries(), []);
}

#[test]
fn an_entry_without_a_record_time_and_without_a_transcript_is_old() {
    let suite = suite!();
    let root = suite.scenario("no-time");
    let path = root.join("s1.jsonl");
    let mut pane = PaneIndex::default();
    pane.add(recorded("s1", &path, 0), 5);
    pane.prune_missing(NOW);
    assert_eq!(pane.entries(), []);
}

#[test]
fn a_transcript_found_later_marks_the_entry_seen() {
    let suite = suite!();
    let root = suite.scenario("found-later");
    let path = root.join("s1.jsonl");
    let mut pane = PaneIndex::default();
    pane.add(recorded("s1", &path, NOW - 60), 5);
    pane.prune_missing(NOW);
    assert!(!pane.entries()[0].transcript_seen);

    root.file("s1.jsonl", "{}\n");
    pane.prune_missing(NOW);
    assert!(pane.entries()[0].transcript_seen);
}

fn set_modified(path: &Path, modified: SystemTime) {
    File::options()
        .write(true)
        .open(path)
        .unwrap()
        .set_modified(modified)
        .unwrap();
}

#[test]
fn prune_except_drops_stale_indexes_and_keeps_live_recent_and_non_index_files() {
    let suite = suite!();
    let root = suite.scenario("prune");
    let listed = SystemTime::now();
    let older = listed - Duration::from_secs(60);
    let newer = listed + Duration::from_secs(60);

    let live_block = BlockId::try_new("0190f3a2-7c41").unwrap();
    let live_path = root.file("0190f3a2-7c41.json", "{}");
    let stale_path = root.file("0190f3a2-dead.json", "{}");
    let recent_path = root.file("0190f3a2-beef.json", "{}");
    let notes_path = root.file("notes.txt", "ignore");
    let bad_name_path = root.file("not-a-block.json", "{}");
    for path in [&live_path, &stale_path, &notes_path, &bad_name_path] {
        set_modified(path, older);
    }
    set_modified(&recent_path, newer);

    let live = HashSet::from([live_block]);
    prune_except(root.path(), &live, listed).unwrap();

    assert!(root.exists("0190f3a2-7c41.json"));
    assert!(!root.exists("0190f3a2-dead.json"));
    assert!(root.exists("0190f3a2-beef.json"));
    assert!(root.exists("notes.txt"));
    assert!(root.exists("not-a-block.json"));
}
