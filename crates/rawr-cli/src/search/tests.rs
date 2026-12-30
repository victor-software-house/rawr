//! `rawr search` against the Claude Code folder under `tests/fixtures/claude/`.

use clap::{Parser, error::ErrorKind};
use ctl_core::{
    format,
    prelude::{ColorMode, Present, RenderOptions, View},
};
use ctl_fixture::{FixtureDir, fixtures, suite};
use insta::assert_snapshot;
use rstest::rstest;

use super::*;
use crate::{Cli, Command, Outcome};

const SHOP: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";
const NOTES: &str = "8d1f4b36-2c7a-4e95-b0d3-6a9e1c5f7b42";
const CART: &str = "c47a9e05-6b2d-4f18-8e3a-1d5c7b0f9a63";
const PANE: &str = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0a";

fn claude() -> FixtureDir {
    fixtures!("claude")
}

/// Pane indexes that list none of the fixture's sessions.
fn state() -> FixtureDir {
    fixtures!("state")
}

fn words(text: &str) -> Vec<String> {
    text.split_whitespace().map(str::to_owned).collect()
}

fn ids(matches: &[Match]) -> Vec<&str> {
    matches.iter().map(Match::session).collect()
}

fn find(text: &str, pane: Option<&BlockId>) -> Vec<Match> {
    run(claude().path(), state().path(), &words(text), pane).unwrap()
}

#[test]
fn a_word_in_a_prompt_finds_its_session_with_the_matching_line() {
    assert_eq!(
        serde_json::to_value(find("coupon", None)).unwrap(),
        serde_json::json!([{
            "session": SHOP,
            "title": "Fix the checkout total",
            "folder": "/work/shop",
            "line": "the coupon field rejects valid codes",
            "prompts": 3,
        }])
    );
}

#[test]
fn every_word_must_match_in_any_case() {
    assert_eq!(ids(&find("CHECKOUT Total", None)), [SHOP]);
    assert!(find("checkout refund", None).is_empty());
}

#[test]
fn a_folder_matches_with_no_line_and_the_newest_session_comes_first() {
    let found = find("shop", None);
    assert_eq!(ids(&found), [SHOP, CART]);
    assert_eq!(found[0].line(), None);
    assert_eq!(found[1].title(), "Rename the cart module");
    assert_eq!(found[1].prompts(), 1);
}

#[test]
fn a_word_only_the_transcript_has_finds_the_session_after_the_prompt_matches() {
    let found = find("idempotency", None);
    assert_eq!(ids(&found), [CART]);
    let line = found[0].line().unwrap();
    assert!(line.contains("idempotency key"), "{line}");
}

#[test]
fn blank_words_find_nothing() {
    assert!(
        run(claude().path(), state().path(), &["  ".to_owned()], None)
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_pane_s_own_sessions_come_first() {
    let pane = BlockId::try_new(PANE).unwrap();
    assert_eq!(ids(&find("work", None)), [SHOP, NOTES, CART]);
    let suite = suite!();
    let dir = suite.scenario("pane");
    let index = serde_json::json!({ "entries": [{
        "session_id": CART,
        "cwd": "/work/shop",
        "transcript": claude().path().join(format!("projects/-work-shop/{CART}.jsonl")),
        "recorded_at": 1,
    }] });
    dir.file(format!("{}.json", pane.as_str()), index.to_string());
    let ranked = run(claude().path(), dir.path(), &words("work"), Some(&pane)).unwrap();
    assert_eq!(ids(&ranked), [CART, SHOP, NOTES]);
    // A pane with no index ranks nothing first.
    assert_eq!(ids(&find("work", Some(&pane))), [SHOP, NOTES, CART]);
}

#[test]
fn search_takes_words_and_a_pane() {
    let cli = Cli::try_parse_from([
        "rawr", "search", "coupon", "codes", "--pane", PANE, "--format", "json",
    ])
    .unwrap();
    let Some(Command::Search(args)) = cli.command else {
        panic!("search is the search verb");
    };
    assert_eq!(args.words, ["coupon", "codes"]);
    assert_eq!(args.pane.unwrap().rex_id(), PANE);
}

#[rstest]
#[case::missing_words(&["rawr", "search"], ErrorKind::MissingRequiredArgument)]
#[case::invalid_pane(&["rawr", "search", "x", "--pane", "nonsense"], ErrorKind::ValueValidation)]
fn search_rejects_invalid_arguments(#[case] argv: &[&str], #[case] expected: ErrorKind) {
    let error = Cli::try_parse_from(argv).unwrap_err();
    assert_eq!(error.kind(), expected, "{argv:?}");
}

#[test]
fn the_matches_print_as_a_table_and_as_json() {
    let outcome = Outcome::Search {
        matches: find("coupon", None),
    };
    let Outcome::Search { matches } = &outcome else {
        panic!("a search outcome");
    };
    let text = document(matches).render(RenderOptions::new(ColorMode::Never).width(300));
    assert_snapshot!("search_table", text);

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
