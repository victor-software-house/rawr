//! `rawr go` against a fake Rex server and the pane indexes under
//! `tests/fixtures/state/`.

use clap::{Parser, error::ErrorKind};
use ctl_core::{
    format,
    prelude::{ColorMode, FormatName, Present, View},
};
use ctl_fixture::{fixture, fixtures};
use rawr_core::session::SessionId;
use rawr_rex::{
    Client,
    fake::{FakeServer, HANDSHAKE},
    go::{Went, run},
};
use rstest::rstest;

use crate::{Cli, Command, Outcome};

/// Recorded by pane 1 of `tests/fixtures/state/`.
const RECORDED: &str = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
/// Only a transcript under `tests/fixtures/claude/` has it.
const TRANSCRIPT_ONLY: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";
const REX_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";
const BLOCK: &str = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01";

fn session(id: &str) -> SessionId {
    id.parse().unwrap()
}

#[test]
fn the_pane_that_recorded_the_session_is_shown_and_named() {
    let script = fixture!("rex/go-pane.jsonl").text();
    let server = FakeServer::start("go-pane", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let went = run(
        &mut client,
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &session(RECORDED),
    )
    .unwrap();
    assert_eq!(
        went,
        Went {
            session: RECORDED.to_owned(),
            rex_session: REX_SESSION.to_owned(),
            block: BLOCK.to_owned(),
        }
    );
    assert_eq!(
        went.line(),
        format!("Showed session {RECORDED} in pane {BLOCK}, of Rex session {REX_SESSION}")
    );
    drop(client);
    server.finish();
}

#[test]
fn a_zoom_over_the_pane_and_a_minimized_layer_are_undone_first() {
    let script = fixture!("rex/go-covered.jsonl").text();
    let server = FakeServer::start("go-covered", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    run(
        &mut client,
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &session(RECORDED),
    )
    .unwrap();
    drop(client);
    server.finish();
}

#[test]
fn a_pane_that_does_not_come_into_view_is_an_error() {
    let script = fixture!("rex/go-not-in-view.jsonl").text();
    let server = FakeServer::start("go-not-in-view", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let error = run(
        &mut client,
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &session(RECORDED),
    )
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "the pane did not come into view, so rawr stayed where it is"
    );
    drop(client);
    server.finish();
}

#[test]
fn a_pane_that_no_rex_session_has_is_named_in_the_error() {
    let script = fixture!("rex/go-no-rex-session.jsonl").text();
    let server = FakeServer::start("go-no-rex-session", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let error = run(
        &mut client,
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &session(RECORDED),
    )
    .unwrap_err();
    assert_eq!(error.to_string(), format!("{BLOCK} is in no Rex session"));
    drop(client);
    server.finish();
}

#[test]
fn a_session_no_pane_recorded_has_no_pane_to_show() {
    let server = FakeServer::start("go-no-pane", &[HANDSHAKE]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let error = run(
        &mut client,
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &session(TRANSCRIPT_ONLY),
    )
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        format!("no pane recorded session {TRANSCRIPT_ONLY}, so there is no pane to show")
    );
    drop(client);
    server.finish();
}

#[test]
fn an_unknown_session_is_not_found() {
    let server = FakeServer::start("go-unknown", &[HANDSHAKE]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let unknown = session("00000000-0000-4000-8000-000000000000");
    let error = run(
        &mut client,
        fixtures!("state").path(),
        fixtures!("claude").path(),
        &unknown,
    )
    .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("00000000-0000-4000-8000-000000000000"),
        "{error}"
    );
    drop(client);
    server.finish();
}

#[test]
fn go_takes_one_session_id() {
    let cli = Cli::try_parse_from(["rawr", "go", RECORDED, "--format", "json"]).unwrap();
    let Some(Command::Go(args)) = cli.command else {
        panic!("go is the go verb");
    };
    assert_eq!(args.session.as_str(), RECORDED);
    assert_eq!(args.output.format, Some(FormatName::JSON));
}

#[rstest]
#[case::missing_session(&["rawr", "go"], ErrorKind::MissingRequiredArgument)]
#[case::invalid_uuid(&["rawr", "go", "not-a-uuid"], ErrorKind::ValueValidation)]
#[case::extra_argument(&["rawr", "go", RECORDED, RECORDED], ErrorKind::UnknownArgument)]
fn go_rejects_invalid_arguments(#[case] argv: &[&str], #[case] expected: ErrorKind) {
    let error = Cli::try_parse_from(argv).unwrap_err();
    assert_eq!(error.kind(), expected, "{argv:?}");
}

#[test]
fn a_go_reports_the_session_its_rex_session_and_block_in_a_line_and_as_json() {
    let outcome = Outcome::Go(Went {
        session: RECORDED.to_owned(),
        rex_session: REX_SESSION.to_owned(),
        block: BLOCK.to_owned(),
    });
    let line = View::new(&format::PRETTY, ColorMode::Never)
        .capture(&outcome)
        .unwrap();
    assert_eq!(
        line.text().trim_end(),
        format!("Showed session {RECORDED} in pane {BLOCK}, of Rex session {REX_SESSION}")
    );
    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .unwrap();
    let json: serde_json::Value = serde_json::from_str(json.text()).unwrap();
    assert_eq!(
        json,
        serde_json::json!({
            "outcome": "go",
            "session": RECORDED,
            "rex_session": REX_SESSION,
            "block": BLOCK,
        })
    );
    assert_eq!(outcome.exit_code(), 0);
}
