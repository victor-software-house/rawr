use std::{env, process, slice};

use indoc::formatdoc;

use super::*;

const SHOP: &str = "b8e4d7c2-1a9f-4e63-8d07-2c5f9a3e6b14";
const GONE: &str = "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33";
const NOTES: &str = "0c3e9a41-77d2-4b8e-a1f6-5d2b8c9e0f17";

/// A Claude Code folder with a history naming three sessions, two of
/// which still have a transcript.
fn fixture(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("rawr-catalog-{name}-{}", process::id()));
    let shop = dir.join("projects/-home-dev-code-shop");
    let notes = dir.join("projects/-home-dev-notes");
    fs::create_dir_all(&shop).unwrap();
    fs::create_dir_all(&notes).unwrap();
    fs::write(shop.join(format!("{SHOP}.jsonl")), "{}\n").unwrap();
    fs::write(
        notes.join(format!("{NOTES}.jsonl")),
        "{\"type\":\"ai-title\",\"aiTitle\":\"Weekly notes draft\"}\n",
    )
    .unwrap();
    fs::write(
        dir.join("history.jsonl"),
        formatdoc!(
            r#"
                {{"display":"/config","pastedContents":{{}},"timestamp":90,"project":"/home/dev/code/shop","sessionId":"{shop}"}}
                {{"display":"Fix the login page\nand more","pastedContents":{{}},"timestamp":100,"project":"/home/dev/code/shop","sessionId":"{shop}"}}
                {{"display":"old prompt","pastedContents":{{}},"timestamp":150,"project":"/home/dev/code/shop","sessionId":"{gone}"}}
                {{"display":"Draft the weekly notes","pastedContents":{{}},"timestamp":200,"project":"/home/dev/notes","sessionId":"{notes}"}}
                not json
                {{"display":"the redirect loops","pastedContents":{{}},"timestamp":300,"project":"/home/dev/code/shop","sessionId":"{shop}"}}
            "#,
            shop = SHOP,
            gone = GONE,
            notes = NOTES,
        ),
    )
    .unwrap();
    dir
}

fn ids(agents: &[Agent]) -> Vec<&str> {
    agents
        .iter()
        .map(|agent| agent.session_id.as_str())
        .collect()
}

#[test]
fn only_sessions_with_a_transcript_are_found_newest_first() {
    let dir = fixture("load");
    let found = load(&dir, &HashSet::new()).unwrap();
    let agents: Vec<Agent> = found.iter().map(|found| found.agent.clone()).collect();
    assert_eq!(ids(&agents), [SHOP, NOTES]);
    assert_eq!(agents[0].title, "Fix the login page");
    assert_eq!(agents[1].title, "Weekly notes draft");
    assert_eq!(agents[0].cwd, "/home/dev/code/shop");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_live_session_is_not_found() {
    let dir = fixture("live");
    let live = HashSet::from([SHOP.to_owned()]);
    let found = load(&dir, &live).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].agent.session_id, NOTES);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn every_word_must_match_in_any_prompt_ignoring_case() {
    let dir = fixture("match");
    let catalog = load(&dir, &HashSet::new()).unwrap();
    assert_eq!(
        ids(&search(&[], &catalog, &terms("LOGIN redirect"))),
        [SHOP]
    );
    assert_eq!(search(&[], &catalog, &terms("login checkout")), Vec::new());
    assert_eq!(ids(&search(&[], &catalog, &terms("notes"))), [NOTES]);
    assert_eq!(ids(&search(&[], &catalog, &terms("draft"))), [NOTES]);
    assert_eq!(ids(&search(&[], &catalog, &terms(""))), [SHOP, NOTES]);
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_pane_s_sessions_come_first_and_once() {
    let dir = fixture("pane");
    let catalog = load(&dir, &HashSet::new()).unwrap();
    let mut pane = catalog[1].agent.clone();
    pane.title = "Weekly notes".to_owned();
    let results = search(slice::from_ref(&pane), &catalog, &terms("dev"));
    assert_eq!(ids(&results), [NOTES, SHOP]);
    assert_eq!(results[0].title, "Weekly notes");
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_long_first_prompt_is_cut_with_an_ellipsis() {
    let long = "word ".repeat(40);
    let cut = title(&long);
    assert!(cut.ends_with('…'));
    assert!(cut.chars().count() <= TITLE_CHARS + 1);
    assert_eq!(title(&["  ", "", ""].join("\n")), UNTITLED);
    assert_eq!(title("\u{1b}[2Jhi"), "[2Jhi");
}

#[test]
fn a_snippet_stays_around_the_match_after_lowercasing_lengthens_the_text() {
    let before = "İ".repeat(300);
    let text = format!("{before} needle {}", "x".repeat(300));
    assert!(around(&text, "needle").contains("needle"));
    let text = format!("{before} needle");
    assert!(around(&text, "needle").contains("needle"));
}

#[test]
fn a_snippet_of_plain_text_is_cut_around_the_match() {
    let text = format!("{} needle {}", "a".repeat(100), "b".repeat(200));
    assert_eq!(around(&text, "needle"), format!("…{}…", &text[48..208]));
}
