use std::slice;

use ctl_fixture::{fixtures, suite};

use super::*;

const SHOP: &str = "b8e4d7c2-1a9f-4e63-8d07-2c5f9a3e6b14";
const NOTES: &str = "0c3e9a41-77d2-4b8e-a1f6-5d2b8c9e0f17";

fn ids(agents: &[Agent]) -> Vec<&str> {
    agents
        .iter()
        .map(|agent| agent.session_id.as_str())
        .collect()
}

#[test]
fn only_sessions_with_a_transcript_are_found_newest_first() {
    let dir = fixtures!("catalog");
    let found = load(dir.path(), &HashSet::new()).unwrap();
    let agents: Vec<Agent> = found.iter().map(|found| found.agent.clone()).collect();
    assert_eq!(ids(&agents), [SHOP, NOTES]);
    assert_eq!(agents[0].title, "Fix the login page");
    assert_eq!(agents[1].title, "Weekly notes draft");
    assert_eq!(agents[0].cwd, "/home/dev/code/shop");
}

#[test]
fn a_live_session_is_not_found() {
    let dir = fixtures!("catalog");
    let live = HashSet::from([SHOP.to_owned()]);
    let found = load(dir.path(), &live).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].agent.session_id, NOTES);
}

#[test]
fn every_word_must_match_in_any_prompt_ignoring_case() {
    let dir = fixtures!("catalog");
    let catalog = load(dir.path(), &HashSet::new()).unwrap();
    assert_eq!(
        ids(&search(&[], &catalog, &terms("LOGIN redirect"))),
        [SHOP]
    );
    assert_eq!(search(&[], &catalog, &terms("login checkout")), Vec::new());
    assert_eq!(ids(&search(&[], &catalog, &terms("notes"))), [NOTES]);
    assert_eq!(ids(&search(&[], &catalog, &terms("draft"))), [NOTES]);
    assert_eq!(ids(&search(&[], &catalog, &terms(""))), [SHOP, NOTES]);
}

#[test]
fn the_pane_s_sessions_come_first_and_once() {
    let dir = fixtures!("catalog");
    let catalog = load(dir.path(), &HashSet::new()).unwrap();
    let mut pane = catalog[1].agent.clone();
    pane.title = "Weekly notes".to_owned();
    let results = search(slice::from_ref(&pane), &catalog, &terms("dev"));
    assert_eq!(ids(&results), [NOTES, SHOP]);
    assert_eq!(results[0].title, "Weekly notes");
}

#[test]
fn a_long_first_prompt_is_cut_with_an_ellipsis() {
    let long = "word ".repeat(40);
    let cut = title(&long);
    assert!(cut.ends_with('…'));
    assert!(cut.chars().count() <= TITLE_CHARS + 1);
    assert_eq!(title(&["  "; 3].join("\n")), UNTITLED);
    assert_eq!(title("\u{1b}[2Jhi"), "[2Jhi");
}

#[test]
fn a_snippet_stays_around_the_match_after_lowercasing_lengthens_the_text() {
    let before = "İ".repeat(300);
    let text = format!("{before} needle {}", "x".repeat(300));
    assert_eq!(
        around(&text, "needle"),
        format!("…{} needle {}…", "İ".repeat(52), "x".repeat(100))
    );
    let text = format!("{before} needle");
    assert_eq!(
        around(&text, "needle"),
        format!("…{} needle", "İ".repeat(52))
    );
}

#[test]
fn a_snippet_of_plain_text_is_cut_around_the_match() {
    let text = format!("{} needle {}", "a".repeat(100), "b".repeat(200));
    assert_eq!(around(&text, "needle"), format!("…{}…", &text[48..208]));
}

#[test]
fn deep_scans_multi_part_transcript_for_spoken_terms() {
    let suite = suite!();
    let root = suite.scenario("deep");
    let filler = format!(
        "{{\"type\":\"assistant\",\"message\":\"{}\"}}\n",
        "z".repeat(4000)
    );
    let mut transcript = String::from(
        "{\"type\":\"assistant\",\"message\":\"found unique-deep-term in earlier chunk\"}\n",
    );
    for _ in 0..80 {
        transcript.push_str(&filler);
    }
    root.file(format!("projects/-work/{SHOP}.jsonl"), transcript);
    root.file(
        "history.jsonl",
        format!(
            "{{\"display\":\"initial prompt\",\"timestamp\":100,\"project\":\"/work\",\"sessionId\":\"{SHOP}\"}}\n"
        ),
    );
    let catalog = load(root.path(), &HashSet::new()).unwrap();
    let found = deep(
        &catalog,
        &terms("unique-deep-term"),
        &HashSet::new(),
        || false,
    );
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].agent.session_id, SHOP);
    assert!(
        found[0]
            .snippet
            .as_deref()
            .is_some_and(|snippet| snippet.contains("unique-deep-term"))
    );
    assert!(
        deep(
            &catalog,
            &terms("unique-deep-term"),
            &HashSet::from([SHOP.to_owned()]),
            || false
        )
        .is_empty()
    );
    assert!(
        deep(
            &catalog,
            &terms("unique-deep-term"),
            &HashSet::new(),
            || true
        )
        .is_empty()
    );
}
