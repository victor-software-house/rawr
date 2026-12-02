//! `rawr show` against the transcript under `testdata/claude/`.

use std::path::{Path, PathBuf};

use ctl_core::document::Link;
use ctl_core::format;

use super::*;
use crate::{Cli, Command, Outcome};

const SHOP: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";

fn fixture_dir(folder: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(folder)
}

/// The panel of the fixture session. `testdata/state/` has no pane that
/// recorded it, so the transcript tells its folder.
fn panel() -> Panel {
    run(
        &fixture_dir("state"),
        &fixture_dir("claude"),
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
    let text = rendered(&panel());
    let in_order = [
        "Fix the checkout total",
        "sonnet-5-5 · on fix/checkout-total · 2 prompts · 3 replies · 400 tokens out · 1 sub-agents",
        "started 2026-11-13T09:00:00.000Z · last activity 2026-11-13T09:30:00.000Z",
        "Tasks  1 of 2",
        "Reproduce the rounding error",
        "Add a regression test",
        "Pull requests",
        "acme/shop#42",
        "https://github.com/acme/shop/pull/42",
        "Last prompt",
        "the coupon field rejects valid codes",
        "Changed files  1",
        "/work/shop/src/cart.rs",
        "Read files  1",
        "/work/shop/README.md",
    ];
    let mut from = 0;
    for part in in_order {
        let at = text[from..]
            .find(part)
            .unwrap_or_else(|| panic!("{part} is missing, or out of order, in {text}"));
        from += at + part.len();
    }
    for (mark, subject) in [
        ('✔', "Reproduce the rounding error"),
        ('○', "Add a regression test"),
    ] {
        assert!(
            text.lines()
                .any(|line| line.contains(mark) && line.contains(subject)),
            "{mark} {subject} are not on one line in {text}"
        );
    }
    // A file the session changed shows once, with the changes.
    assert_eq!(text.matches("/work/shop/src/cart.rs").count(), 1, "{text}");
}

/// `text` as an OSC 8 hyperlink to `url`.
fn hyperlink(url: &str, text: &str) -> String {
    format!("\u{1b}]8;;{url}\u{1b}\\{text}\u{1b}]8;;\u{1b}\\")
}

fn file_hyperlink(path: &str) -> String {
    hyperlink(Link::file(path).unwrap().as_str(), path)
}

#[test]
fn the_paths_and_pull_requests_are_hyperlinks_where_colour_is_forced() {
    let mut panel = panel();
    panel.files_changed.push(Touched {
        path: "src/relative.rs".to_owned(),
        count: 1,
    });
    let text = panel
        .document()
        .render(RenderOptions::new(ColorMode::Always).width(200));
    for path in [
        "/work/shop",
        panel.transcript.as_str(),
        "/work/shop/src/cart.rs",
        "/work/shop/README.md",
    ] {
        assert!(text.contains(&file_hyperlink(path)), "{path} in {text:?}");
    }
    let url = "https://github.com/acme/shop/pull/42";
    assert!(text.contains(&hyperlink(url, url)), "{text:?}");
    // A relative path is text, with no link around it.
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
        &fixture_dir("state"),
        &fixture_dir("claude"),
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
fn show_takes_one_session_id_and_refuses_anything_else() {
    use clap::Parser;
    use clap::error::ErrorKind;
    let cli = Cli::try_parse_from(["rawr", "show", SHOP]).unwrap();
    let Some(Command::Show(args)) = cli.command else {
        panic!("show is the show verb");
    };
    assert_eq!(args.session.as_str(), SHOP);
    for (argv, kind) in [
        (&["rawr", "show"][..], ErrorKind::MissingRequiredArgument),
        (&["rawr", "show", "not-a-uuid"], ErrorKind::ValueValidation),
    ] {
        let error = Cli::try_parse_from(argv).unwrap_err();
        assert_eq!(error.kind(), kind, "{argv:?}");
    }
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
