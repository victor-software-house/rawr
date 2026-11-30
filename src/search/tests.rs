//! `rawr search` against the Claude Code folder under `testdata/claude/`.

use std::path::{Path, PathBuf};
use std::{env, fs, process};

use ctl_core::format;

use super::*;
use crate::{Cli, Command, Outcome};

const SHOP: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";
const NOTES: &str = "8d1f4b36-2c7a-4e95-b0d3-6a9e1c5f7b42";
const CART: &str = "c47a9e05-6b2d-4f18-8e3a-1d5c7b0f9a63";
const PANE: &str = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0a";

fn claude() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/claude")
}

/// Pane indexes that list none of the fixture's sessions.
fn state() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata/state")
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn ids(matches: &[Match]) -> Vec<&str> {
    matches.iter().map(|found| found.session.as_str()).collect()
}

fn find(text: &str, pane: Option<&BlockId>) -> Vec<Match> {
    run(&claude(), &state(), &words(text), pane).unwrap()
}

/// A state folder of its own whose pane `PANE` lists the cart session.
fn pane_state(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("rawr-search-{name}-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let index = serde_json::json!({ "entries": [{
        "session_id": CART,
        "cwd": "/work/shop",
        "transcript": claude().join(format!("projects/-work-shop/{CART}.jsonl")),
        "recorded_at": 1,
    }] });
    let block = BlockId::try_new(PANE).unwrap();
    fs::write(
        dir.join(format!("{}.json", block.as_str())),
        index.to_string(),
    )
    .unwrap();
    dir
}

#[test]
fn a_word_in_a_prompt_finds_its_session_with_the_matching_line() {
    assert_eq!(
        find("coupon", None),
        [Match {
            session: SHOP.to_owned(),
            title: "Fix the checkout total".to_owned(),
            folder: "/work/shop".to_owned(),
            line: Some("the coupon field rejects valid codes".to_owned()),
            prompts: 3,
        }]
    );
}

#[test]
fn every_word_must_match_in_any_case() {
    assert_eq!(ids(&find("CHECKOUT Total", None)), [SHOP]);
    assert_eq!(find("checkout refund", None), Vec::new());
}

#[test]
fn a_folder_matches_with_no_line_and_the_newest_session_comes_first() {
    let found = find("shop", None);
    assert_eq!(ids(&found), [SHOP, CART]);
    assert_eq!(found[0].line, None);
    assert_eq!(found[1].title, "Rename the cart module");
    assert_eq!(found[1].prompts, 1);
}

#[test]
fn a_word_only_the_transcript_has_finds_the_session_after_the_prompt_matches() {
    let found = find("idempotency", None);
    assert_eq!(ids(&found), [CART]);
    let line = found[0].line.as_deref().unwrap();
    assert!(line.contains("idempotency key"), "{line}");
}

#[test]
fn blank_words_find_nothing() {
    assert_eq!(
        run(&claude(), &state(), &["  ".to_owned()], None).unwrap(),
        Vec::new()
    );
}

#[test]
fn a_pane_s_own_sessions_come_first() {
    let pane = BlockId::try_new(PANE).unwrap();
    assert_eq!(ids(&find("work", None)), [SHOP, NOTES, CART]);
    let dir = pane_state("pane");
    let ranked = run(&claude(), &dir, &words("work"), Some(&pane)).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    assert_eq!(ids(&ranked), [CART, SHOP, NOTES]);
    // A pane with no index ranks nothing first.
    assert_eq!(ids(&find("work", Some(&pane))), [SHOP, NOTES, CART]);
}

#[test]
fn search_takes_words_and_a_pane_and_needs_a_word() {
    use clap::Parser;
    use clap::error::ErrorKind;
    let cli = Cli::try_parse_from([
        "rawr", "search", "coupon", "codes", "--pane", PANE, "--format", "json",
    ])
    .unwrap();
    let Some(Command::Search(args)) = cli.command else {
        panic!("search is the search verb");
    };
    assert_eq!(args.words, ["coupon", "codes"]);
    assert_eq!(args.pane.unwrap().rex_id(), PANE);
    for (argv, kind) in [
        (&["rawr", "search"][..], ErrorKind::MissingRequiredArgument),
        (
            &["rawr", "search", "x", "--pane", "nonsense"],
            ErrorKind::ValueValidation,
        ),
    ] {
        let error = Cli::try_parse_from(argv).unwrap_err();
        assert_eq!(error.kind(), kind, "{argv:?}");
    }
}

#[test]
fn the_matches_print_as_a_table_and_as_json() {
    let outcome = Outcome::Search {
        matches: find("coupon", None),
    };
    let Outcome::Search { matches } = &outcome else {
        panic!("a search outcome");
    };
    let text = Document::new()
        .table(table(matches))
        .render(RenderOptions::new(ColorMode::Never).width(300));
    for cell in [
        "Title",
        "Folder",
        "Match",
        "Session",
        "Fix the checkout total",
        "/work/shop",
        "the coupon field rejects valid codes",
        SHOP,
    ] {
        assert!(text.contains(cell), "{cell} is missing from {text}");
    }
    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(json.text()).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "outcome": "search",
            "matches": [{
                "session": SHOP,
                "title": "Fix the checkout total",
                "folder": "/work/shop",
                "line": "the coupon field rejects valid codes",
                "prompts": 3,
            }],
        })
    );
    assert_eq!(outcome.exit_code(), 0);
    let none = Outcome::Search {
        matches: Vec::new(),
    };
    assert_eq!(
        View::new(&format::PRETTY, ColorMode::Never)
            .capture(&none)
            .unwrap()
            .text(),
        ""
    );
}
