//! `rawr show` against the transcript under `tests/fixtures/claude/`.

use clap::{Parser, error::ErrorKind};
use ctl_core::{
    document::{Block, Link},
    format,
    prelude::{ColorMode, Present, RenderOptions, Role, View},
};
use ctl_fixture::fixtures;
use insta::assert_snapshot;
use rawr_core::facts::Task;
use rstest::rstest;

use super::*;
use crate::{Cli, Command, Outcome};

const SHOP: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";

/// The panel of the fixture session. `tests/fixtures/state/` has no pane that
/// recorded it, so the transcript tells its folder.
fn panel() -> Panel {
    run(
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &SHOP.parse().unwrap(),
    )
    .unwrap()
}

fn rendered(panel: &Panel) -> String {
    panel
        .document()
        .render(RenderOptions::new(ColorMode::Never).width(200))
}

#[test]
fn the_panel_has_every_fact_the_transcript_gives() {
    let mut json = serde_json::to_value(panel()).unwrap();
    let transcript = json.as_object_mut().unwrap().remove("transcript").unwrap();
    assert!(
        transcript
            .as_str()
            .unwrap()
            .ends_with(&format!("projects/-work-shop/{SHOP}.jsonl")),
        "{transcript}"
    );
    assert_eq!(
        json,
        serde_json::json!({
            "session": SHOP,
            "title": "Fix the checkout total",
            "folder": "/work/shop",
            "model": "claude-sonnet-5-5",
            "branch": "fix/checkout-total",
            "prs": [{
                "repo": "acme/shop",
                "number": 42,
                "url": "https://github.com/acme/shop/pull/42",
            }],
            "started": "2026-11-13T09:00:00.000Z",
            "last_activity": "2026-11-13T09:30:00.000Z",
            "prompts": 2,
            "replies": 3,
            "output_tokens": 400,
            "sub_agents": 1,
            "tasks": [
                { "id": "1", "subject": "Reproduce the rounding error", "status": "completed" },
                { "id": "2", "subject": "Add a regression test", "status": "pending" },
            ],
            "last_prompt": "the coupon field rejects valid codes",
            "files_changed": [{ "path": "/work/shop/src/cart.rs", "count": 1 }],
            "files_read": [
                { "path": "/work/shop/src/cart.rs", "count": 2 },
                { "path": "/work/shop/README.md", "count": 1 },
            ],
        })
    );
}

#[test]
fn the_pretty_view_groups_the_facts_as_the_panel_does() {
    let mut panel = panel();
    panel.transcript = format!("/work/claude/projects/-work-shop/{SHOP}.jsonl");
    assert_snapshot!("show_panel_pretty", rendered(&panel));
}

/// `text` as an OSC 8 hyperlink to `url`.
fn hyperlink(url: &str, text: &str) -> String {
    format!("\u{1b}]8;;{url}\u{1b}\\{text}\u{1b}]8;;\u{1b}\\")
}

fn file_hyperlink(path: &str) -> String {
    hyperlink(Link::file(path).unwrap().as_str(), path)
}

#[rstest]
#[case::folder("/work/shop")]
#[case::changed_file("/work/shop/src/cart.rs")]
#[case::read_file("/work/shop/README.md")]
fn absolute_paths_render_as_osc8_hyperlinks_when_color_is_forced(#[case] path: &str) {
    let text = panel()
        .document()
        .render(RenderOptions::new(ColorMode::Always).width(200));
    assert!(text.contains(&file_hyperlink(path)), "{path} in {text:?}");
}

#[test]
fn transcript_path_renders_as_osc8_hyperlink_when_color_is_forced() {
    let panel = panel();
    let text = panel
        .document()
        .render(RenderOptions::new(ColorMode::Always).width(200));
    assert!(
        text.contains(&file_hyperlink(&panel.transcript)),
        "{} in {text:?}",
        panel.transcript
    );
}

#[test]
fn pull_request_url_renders_as_osc8_hyperlink_when_color_is_forced() {
    let url = "https://github.com/acme/shop/pull/42";
    let text = panel()
        .document()
        .render(RenderOptions::new(ColorMode::Always).width(200));
    assert!(text.contains(&hyperlink(url, url)), "{text:?}");
}

#[test]
fn relative_paths_do_not_add_file_hyperlinks_when_color_is_forced() {
    let mut panel = panel();
    panel.facts.files.push(("src/relative.rs".to_owned(), 1));
    let text = panel
        .document()
        .render(RenderOptions::new(ColorMode::Always).width(200));
    assert!(text.contains(" src/relative.rs "), "{text:?}");
    assert_eq!(text.matches("]8;;file://").count(), 4, "{text:?}");
}

#[test]
fn the_plain_view_has_no_escape_sequence() {
    let text = rendered(&panel());
    assert!(!text.contains('\u{1b}'), "{text:?}");
}

#[test]
fn a_session_with_no_transcript_is_not_found() {
    let error = run(
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &"00000000-0000-4000-8000-000000000000".parse().unwrap(),
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("00000000-0000-4000-8000-000000000000"),
        "{error}"
    );
}

#[test]
fn show_takes_one_session_id() {
    let cli = Cli::try_parse_from(["rawr", "show", SHOP]).unwrap();
    let Some(Command::Show(args)) = cli.command else {
        panic!("show is the show verb");
    };
    assert_eq!(args.session.as_str(), SHOP);
}

#[rstest]
#[case::missing_session(&["rawr", "show"], ErrorKind::MissingRequiredArgument)]
#[case::invalid_uuid(&["rawr", "show", "not-a-uuid"], ErrorKind::ValueValidation)]
fn show_rejects_invalid_arguments(#[case] argv: &[&str], #[case] expected: ErrorKind) {
    let error = Cli::try_parse_from(argv).unwrap_err();
    assert_eq!(error.kind(), expected, "{argv:?}");
}

#[test]
fn the_outcome_is_json_with_every_field_and_exits_zero() {
    let outcome = Outcome::Show(Box::new(panel()));
    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(json.text()).unwrap();
    assert_eq!(json["outcome"], "show");
    assert_eq!(json["session"], SHOP);
    assert_eq!(json["files_read"][1]["path"], "/work/shop/README.md");
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn minimal_panel_omits_optional_sections_and_marks_in_progress_tasks() {
    let mut facts = Facts::default();
    facts.tasks.push(Task {
        id: "1".to_owned(),
        subject: "Investigate flaky hook".to_owned(),
        status: "in_progress".to_owned(),
    });
    let panel = Panel {
        session: SHOP.to_owned(),
        title: "Minimal session".to_owned(),
        folder: "/work/shop".to_owned(),
        transcript: "/work/claude/session.jsonl".to_owned(),
        facts,
    };
    let doc = panel.document();
    let [
        Block::Heading(_),
        Block::Fields(_),
        Block::Paragraph(counts),
        Block::Section(tasks_section),
    ] = doc.blocks()
    else {
        panic!("expected heading, fields, counts, and tasks section");
    };
    assert_eq!(counts.plain_text(), "0 prompts · 0 replies");
    assert_eq!(tasks_section.title().plain_text(), "Tasks  0 of 1");
    let [Block::Fields(task_rows)] = tasks_section.body().blocks() else {
        panic!("expected task fields");
    };
    let [(mark, subject)] = task_rows.rows() else {
        panic!("expected one task row");
    };
    assert_eq!(mark.spans()[0].role(), Role::Warning);
    assert_eq!(mark.spans()[0].text(), "●");
    assert_eq!(subject.plain_text(), "Investigate flaky hook");
}
