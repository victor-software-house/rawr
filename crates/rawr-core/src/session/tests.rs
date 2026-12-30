use std::fs::File;

use ctl_fixture::{Root, fixture, fixtures, suite};
use indoc::{formatdoc, indoc};
use insta::assert_snapshot;

use super::*;

fn agent(cwd: &str) -> Agent {
    Agent {
        session_id: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        cwd: cwd.to_owned(),
        title: "t".to_owned(),
        idle: None,
        transcript: PathBuf::new(),
    }
}

#[test]
fn a_gone_folder_is_named_instead_of_resumed() {
    let error = agent("/home/dev/code/gone").resume().unwrap_err();
    assert_snapshot!(error.to_string(), @"/home/dev/code/gone no longer exists");
}

#[test]
fn title_prefers_the_user_title() {
    let path = fixture!("session/prefers-user.jsonl");
    assert_eq!(
        transcript_title(path.path()).as_deref(),
        Some("Named by me")
    );
}

#[test]
fn a_user_title_in_the_head_beats_a_generated_one_in_the_tail() {
    let suite = suite!();
    let root = suite.scenario("tail");
    let filler = format!(
        "{{\"type\":\"user\",\"message\":\"{}\"}}\n",
        "x".repeat(1000)
    );
    let mut text = String::from("{\"type\":\"custom-title\",\"customTitle\":\"Named first\"}\n");
    for _ in 0..2000 {
        text.push_str(&filler);
    }
    text.push_str("{\"type\":\"ai-title\",\"aiTitle\":\"Near the end\"}\n");
    let path = root.file("t.jsonl", text);
    assert_eq!(transcript_title(&path).as_deref(), Some("Named first"));
}

#[test]
fn a_user_title_beats_a_later_generated_one_across_the_window() {
    let suite = suite!();
    let root = suite.scenario("order");
    let filler = format!(
        "{{\"type\":\"user\",\"message\":\"{}\"}}\n",
        "x".repeat(1000)
    );
    let mut text = filler.repeat(100);
    text.push_str("{\"type\":\"custom-title\",\"customTitle\":\"Named by me\"}\n");
    text.push_str(&filler.repeat(40));
    text.push_str("{\"type\":\"ai-title\",\"aiTitle\":\"Later guess\"}\n");
    text.push_str(&filler.repeat(10));
    let path = root.file("t.jsonl", text);
    assert_eq!(transcript_title(&path).as_deref(), Some("Named by me"));
}

#[test]
fn a_title_between_the_windows_is_not_read() {
    let suite = suite!();
    let root = suite.scenario("middle");
    let filler = format!(
        "{{\"type\":\"user\",\"message\":\"{}\"}}\n",
        "x".repeat(1000)
    );
    let mut text = filler.repeat(100);
    text.push_str("{\"type\":\"ai-title\",\"aiTitle\":\"In the middle\"}\n");
    text.push_str(&filler.repeat(100));
    let path = root.file("t.jsonl", text);
    assert_eq!(transcript_title(&path), None);
}

#[test]
fn a_title_file_beats_a_generated_title_in_the_tail() {
    let dir = fixtures!("session/title-file-beats-ai");
    let path = dir.file("7c2e5a10-4b8d-4f61-9a3e-2d5b8c1f6e04.jsonl");
    assert_eq!(
        transcript_title(path.path()).as_deref(),
        Some("Named in the file")
    );
}

#[test]
fn a_user_title_in_the_tail_beats_the_title_file() {
    let dir = fixtures!("session/tail-beats-title-file");
    let path = dir.file("0b9d4e2a-6c71-4f3e-8a52-9e1c7d3b5f20.jsonl");
    assert_eq!(
        transcript_title(path.path()).as_deref(),
        Some("Named later")
    );
}

/// Writes a transcript that names its session `title`, and returns what
/// `resumable` stats it as.
fn named(root: &Root<'_>, relative: &str, title: &str) -> (SystemTime, u64) {
    let path = root.file(
        relative,
        format!("{{\"type\":\"custom-title\",\"customTitle\":\"{title}\"}}\n"),
    );
    let meta = fs::metadata(&path).unwrap();
    (meta.modified().unwrap(), meta.len())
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
fn a_title_is_read_again_only_when_its_transcript_changed() {
    let suite = suite!();
    let root = suite.scenario("cache");
    let path = root.join("t.jsonl");
    let (modified, len) = named(&root, "t.jsonl", "Alpha one");
    let mut titles = Titles::default();
    assert_eq!(
        titles.title(&path, modified, len).as_deref(),
        Some("Alpha one")
    );

    // Same length, same modified time: the cached title stands, whether it
    // sits in this round or the last one.
    assert_eq!(named(&root, "t.jsonl", "Bravo two").1, len);
    set_modified(&path, modified);
    assert_eq!(
        titles.title(&path, modified, len).as_deref(),
        Some("Alpha one")
    );
    titles.sweep();
    assert_eq!(
        titles.title(&path, modified, len).as_deref(),
        Some("Alpha one")
    );

    // A new modified time reads the file again.
    let later = modified + Duration::from_secs(5);
    assert_eq!(
        titles.title(&path, later, len).as_deref(),
        Some("Bravo two")
    );

    // So does a new length.
    let (_, longer) = named(&root, "t.jsonl", "Charlie three");
    assert_eq!(
        titles.title(&path, later, longer).as_deref(),
        Some("Charlie three")
    );
}

#[test]
fn a_title_is_read_again_when_its_title_file_changes() {
    let suite = suite!();
    let root = suite.scenario("side");
    let path = root.file("s.jsonl", "{\"type\":\"user\"}\n");
    let meta = fs::metadata(&path).unwrap();
    let (modified, len) = (meta.modified().unwrap(), meta.len());
    let mut titles = Titles::default();
    assert_eq!(titles.title(&path, modified, len), None);
    let side = root.file("s/custom-title.json", r#"{"customTitle":"Saved apart"}"#);
    assert_eq!(side, title_file_path(&path));
    assert_eq!(
        titles.title(&path, modified, len).as_deref(),
        Some("Saved apart")
    );
}

#[test]
fn a_title_not_asked_for_between_two_sweeps_is_forgotten() {
    let suite = suite!();
    let root = suite.scenario("sweep");
    let kept = root.join("kept.jsonl");
    let dropped = root.join("dropped.jsonl");
    let (kept_modified, kept_len) = named(&root, "kept.jsonl", "Kept one");
    let (dropped_modified, dropped_len) = named(&root, "dropped.jsonl", "Gone one");
    let mut titles = Titles::default();
    titles.title(&kept, kept_modified, kept_len);
    titles.title(&dropped, dropped_modified, dropped_len);
    titles.sweep();
    titles.title(&kept, kept_modified, kept_len);
    titles.sweep();

    assert_eq!(named(&root, "dropped.jsonl", "Gone two").1, dropped_len);
    set_modified(&dropped, dropped_modified);
    assert_eq!(
        titles
            .title(&dropped, dropped_modified, dropped_len)
            .as_deref(),
        Some("Gone two")
    );
    assert_eq!(named(&root, "kept.jsonl", "Kept two").1, kept_len);
    set_modified(&kept, kept_modified);
    assert_eq!(
        titles.title(&kept, kept_modified, kept_len).as_deref(),
        Some("Kept one")
    );
}

#[test]
fn sanitize_drops_escape_sequences() {
    assert_eq!(sanitize("fix\u{1b}[2Jbuild"), "fix[2Jbuild");
    assert_eq!(
        sanitize(indoc! {"
            two
            lines\tand a tab"}),
        "two lines and a tab"
    );
}

#[test]
fn conversation_idle_ignores_trailing_system_and_handles_large_lines() {
    let suite = suite!();
    let root = suite.scenario("idle");

    // Trailing system and progress records must not reset idle age.
    let big_result = "x".repeat(250_000);
    let content = formatdoc! {
        r#"
            {{"type":"user","timestamp":"2026-11-30T10:00:00Z","message":{{"content":"hello"}}}}
            {{"type":"assistant","timestamp":"2026-11-30T10:05:00Z","message":{{"content":"hi"}}}}
            {{"type":"progress","timestamp":"2026-12-02T10:00:00Z","payload":"{big_result}"}}
            {{"type":"system","timestamp":"2026-12-02T11:50:00Z","subtype":"hook"}}
        "#
    };
    let path = root.file("trailing-system.jsonl", content);

    let now = idle::parse_rfc3339("2026-12-02T12:05:00Z").unwrap();
    let age = conversation_idle(&path, now).unwrap();
    assert_eq!(age, Duration::from_hours(50));

    // Missing file returns None.
    assert_eq!(last_conversation_time(&root.join("missing.jsonl")), None);
}
