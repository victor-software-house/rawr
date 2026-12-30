mod commands;
mod go;
mod sessions;

use std::{path::PathBuf, time::Duration};

use clap::{CommandFactory, Parser, error::ErrorKind};
use ctl_core::{
    format,
    prelude::{ColorMode, Destination, FormatName, Present, View},
};
use ctl_fixture::fixtures;
use insta::{Settings, assert_snapshot};
use rawr_core::{
    index::BlockId,
    session::{self, Agent, SessionId, locate},
    status::{Status, sessions as recorded_sessions},
};
use rawr_daemon::resume::{
    Place, Resumed,
    all::{Fate, Row as ResumeAllRow},
};
use rawr_rex::status::Row as StatusRow;
use rstest::rstest;

use crate::{
    Cli, Command, Outcome,
    startup::{StartupEnv, in_rex_pane, init_script, stand_in_title},
};

const SESSION_ID: &str = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
const BLOCK_ID: &str = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";

fn shown(outcome: &Outcome) -> (String, Destination) {
    let captured = View::new(&format::PRETTY, ColorMode::Never)
        .capture(outcome)
        .expect("an outcome serializes");
    (captured.text().to_owned(), captured.stream())
}

#[test]
fn the_command_line_is_well_formed() {
    Cli::command().debug_assert();
}

#[test]
fn nothing_to_offer_prints_nothing_and_fails() {
    assert_eq!(shown(&Outcome::Nothing).0, "");
    assert_eq!(Outcome::Nothing.exit_code(), 1);
    assert_eq!(shown(&Outcome::Recorded).0, "");
}

#[test]
fn a_closed_app_prints_nothing_and_succeeds() {
    assert_eq!(shown(&Outcome::Closed).0, "");
    assert_eq!(Outcome::Closed.exit_code(), 0);
}

#[test]
fn startup_parses_bare_and_not_beside_a_verb() {
    let cli = Cli::try_parse_from(["rawr", "--startup"]).expect("--startup parses");
    assert!(cli.startup && cli.command.is_none());
    let error = Cli::try_parse_from(["rawr", "--startup", "status"])
        .expect_err("--startup conflicts with a subcommand");
    assert_eq!(error.kind(), ErrorKind::ArgumentConflict);
}

#[test]
fn in_rex_pane_requires_positive_rex_environment_and_no_ide_markers() {
    let rex = StartupEnv {
        term_program: Some("rex"),
        rex_block: Some(BLOCK_ID),
        rex_session: Some("session:0190a000-0000-7000-8000-00000000000a"),
        terminal_emulator: None,
        vscode_pid: None,
        cursor_agent: None,
    };
    assert!(in_rex_pane(&rex));
    assert!(in_rex_pane(&StartupEnv {
        term_program: Some("Rex"),
        ..rex
    }));
    assert!(!in_rex_pane(&StartupEnv {
        term_program: None,
        ..rex
    }));
    assert!(!in_rex_pane(&StartupEnv {
        term_program: Some("vscode"),
        ..rex
    }));
    assert!(!in_rex_pane(&StartupEnv {
        rex_block: None,
        ..rex
    }));
    assert!(!in_rex_pane(&StartupEnv {
        rex_block: Some(""),
        ..rex
    }));
    assert!(!in_rex_pane(&StartupEnv {
        rex_session: None,
        ..rex
    }));
    assert!(!in_rex_pane(&StartupEnv {
        terminal_emulator: Some("JetBrains-JediTerm"),
        ..rex
    }));
    assert!(!in_rex_pane(&StartupEnv {
        vscode_pid: Some("12345"),
        ..rex
    }));
    assert!(!in_rex_pane(&StartupEnv {
        cursor_agent: Some("1"),
        ..rex
    }));
}

#[rstest]
#[case::bash("bash")]
#[case::zsh("zsh")]
#[case::fish("fish")]
fn init_prints_guarded_shell_hook(#[case] shell: &str) {
    let cli = Cli::try_parse_from(["rawr", "init", shell]).expect("init parses");
    let Some(Command::Init(command)) = cli.command else {
        panic!("init is the init verb");
    };
    let outcome = init_script(&command).expect("init script renders");
    let (text, _) = shown(&outcome);
    assert_eq!(outcome.exit_code(), 0);
    let mut settings = Settings::clone_current();
    settings.set_prepend_module_to_snapshot(false);
    let _guard = settings.bind_to_scope();
    assert_snapshot!(format!("init_hook_{shell}"), text);
}

#[test]
fn a_stand_in_is_named_after_its_session_or_its_folder() {
    let mut agent = Agent {
        session_id: "0190f3a2".to_owned(),
        cwd: "/work/shop".to_owned(),
        title: "Fix checkout".to_owned(),
        idle: None,
        transcript: PathBuf::from("/work/shop/session.jsonl"),
    };
    assert_eq!(stand_in_title(&agent), "Fix checkout");
    agent.title.clear();
    assert_eq!(stand_in_title(&agent), "shop");
    agent.title = session::UNTITLED.to_owned();
    assert_eq!(stand_in_title(&agent), "shop");
}

#[rstest]
#[case::pick("pick")]
#[case::find("find")]
fn pick_and_find_are_gone(#[case] verb: &str) {
    let error = Cli::try_parse_from(["rawr", verb]).expect_err("the verb is gone");
    assert_eq!(error.kind(), ErrorKind::InvalidSubcommand, "{verb}");
    assert_eq!(error.exit_code(), 2, "{verb}");
}

#[test]
fn status_lists_panes_as_a_table_and_as_json() {
    let cli = Cli::try_parse_from(["rawr", "status", "--format", "json"])
        .expect("status --format json parses");
    let Some(Command::Status(args)) = cli.command else {
        panic!("status is the status verb");
    };
    assert_eq!(args.output.format, Some(FormatName::JSON));

    let panes = vec![StatusRow {
        pane: "work/shell".to_owned(),
        title: "Fix checkout".to_owned(),
        folder: "/work/shop".to_owned(),
        status: Status::NeedsInput,
        session: SESSION_ID.to_owned(),
        block: BLOCK_ID.to_owned(),
    }];
    let outcome = Outcome::Status { panes };
    let (text, _) = shown(&outcome);
    assert_snapshot!("status_table", text);

    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .expect("an outcome serializes");
    let json: serde_json::Value = serde_json::from_str(json.text()).expect("the output is JSON");
    assert_eq!(json["outcome"], "status");
    assert_eq!(json["panes"][0]["pane"], "work/shell");
    assert_eq!(json["panes"][0]["status"], "needs_input");
    assert_eq!(json["panes"][0]["session"], SESSION_ID);
    assert_eq!(json["panes"][0]["block"], BLOCK_ID);
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn resume_takes_a_uuid_and_a_block() {
    let cli = Cli::try_parse_from(["rawr", "resume", SESSION_ID, "--pane", BLOCK_ID])
        .expect("a UUID and a block parse");
    let Some(Command::Resume(args)) = cli.command else {
        panic!("resume is the resume verb");
    };
    assert_eq!(args.session.expect("a session").as_str(), SESSION_ID);
    assert_eq!(args.placement.pane.expect("a pane").rex_id(), BLOCK_ID);
}

#[rstest]
#[case::invalid_uuid(&["rawr", "resume", "not-a-uuid"], ErrorKind::ValueValidation)]
#[case::invalid_pane(&["rawr", "resume", SESSION_ID, "--pane", "nonsense"], ErrorKind::ValueValidation)]
#[case::pane_and_tab(&["rawr", "resume", SESSION_ID, "--pane", BLOCK_ID, "--tab"], ErrorKind::ArgumentConflict)]
#[case::exec_and_tab(&["rawr", "resume", SESSION_ID, "--exec", "--tab"], ErrorKind::ArgumentConflict)]
#[case::tab_without_session(&["rawr", "resume", "--tab"], ErrorKind::MissingRequiredArgument)]
fn resume_rejects_invalid_arguments(#[case] argv: &[&str], #[case] expected: ErrorKind) {
    let error = Cli::try_parse_from(argv).expect_err("refused");
    assert_eq!(error.kind(), expected, "{argv:?}");
}

#[test]
fn resume_all_parses_alone() {
    let cli = Cli::try_parse_from(["rawr", "resume", "--all"]).expect("--all parses alone");
    let Some(Command::Resume(args)) = cli.command else {
        panic!("resume is the resume verb");
    };
    assert!(args.all && args.session.is_none());
}

#[rstest]
#[case::with_session(&["rawr", "resume", SESSION_ID, "--all"])]
#[case::with_pane(&["rawr", "resume", "--all", "--pane", BLOCK_ID])]
#[case::with_tab(&["rawr", "resume", "--all", "--tab"])]
#[case::with_exec(&["rawr", "resume", "--all", "--exec"])]
#[case::with_show(&["rawr", "resume", "--all", "--show"])]
fn resume_all_rejects_conflicting_flags(#[case] argv: &[&str]) {
    let error = Cli::try_parse_from(argv).expect_err("refused");
    assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{argv:?}");
}

#[test]
fn status_sessions_parses_with_the_output_flags_and_no_arguments() {
    let cli = Cli::try_parse_from(["rawr", "status", "--sessions", "--format", "json"])
        .expect("status --sessions --format json parses");
    let Some(Command::Status(args)) = cli.command else {
        panic!("status is the status verb");
    };
    assert!(args.sessions);
    assert_eq!(args.output.format, Some(FormatName::JSON));
    let error = Cli::try_parse_from(["rawr", "status", "--sessions", "extra"])
        .expect_err("status rejects positional arguments");
    assert_eq!(error.kind(), ErrorKind::UnknownArgument);
    let cli = Cli::try_parse_from(["rawr", "status"]).expect("status parses alone");
    let Some(Command::Status(args)) = cli.command else {
        panic!("status is the status verb");
    };
    assert!(!args.sessions);
}

#[test]
fn held_is_an_unknown_subcommand() {
    let error = Cli::try_parse_from(["rawr", "held"]).expect_err("refused");
    assert_eq!(error.kind(), ErrorKind::InvalidSubcommand);
}

#[test]
fn status_sessions_prints_each_recorded_session_as_json() {
    let state = fixtures!("state");
    let outcome = Outcome::Sessions {
        sessions: recorded_sessions::recorded(state.path()).expect("the fixture lists"),
    };
    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .expect("an outcome serializes");
    let json: serde_json::Value = serde_json::from_str(json.text()).expect("the output is JSON");
    assert_eq!(
        json,
        serde_json::json!({
            "outcome": "sessions",
            "sessions": [
                {
                    "session": SESSION_ID,
                    "block": "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01",
                    "transcript": "/work/claude/projects/-work-shop/0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10.jsonl",
                },
                {
                    "session": "1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11",
                    "block": "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01",
                    "transcript": "/work/claude/projects/-work-shop/1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11.jsonl",
                },
                {
                    "session": "2b5e8c31-6daf-4042-9c73-4f8bae1d6022",
                    "block": "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02",
                    "transcript": "/work/claude/projects/-work-notes/2b5e8c31-6daf-4042-9c73-4f8bae1d6022.jsonl",
                },
            ],
        })
    );
}

#[test]
fn resume_all_fails_when_any_pane_failed_and_lists_each_pane_as_json() {
    let row = |outcome, reason: Option<&str>| ResumeAllRow {
        session: Some(SESSION_ID.to_owned()),
        block: BLOCK_ID.to_owned(),
        outcome,
        reason: reason.map(str::to_owned),
    };
    let outcome = Outcome::ResumedAll {
        panes: vec![
            row(Fate::Resumed, None),
            row(
                Fate::Skipped,
                Some("the pane's own shell is not at its prompt"),
            ),
        ],
    };
    assert_eq!(outcome.exit_code(), 0);
    let failed = Outcome::ResumedAll {
        panes: vec![row(Fate::Failed, Some("claude could not start"))],
    };
    assert_eq!(failed.exit_code(), 1);
    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .expect("an outcome serializes");
    let json: serde_json::Value = serde_json::from_str(json.text()).expect("the output is JSON");
    assert_eq!(json["outcome"], "resumed_all");
    assert_eq!(json["panes"][0]["outcome"], "resumed");
    assert!(json["panes"][0].get("reason").is_none());
    assert_eq!(json["panes"][1]["outcome"], "skipped");
    assert_eq!(
        json["panes"][1]["reason"],
        "the pane's own shell is not at its prompt"
    );
}

#[test]
fn a_resume_reports_where_it_went_in_one_line_and_as_json() {
    let resumed = Resumed {
        session: SESSION_ID.to_owned(),
        rex_session: "session:0190a000-0000-7000-8000-00000000000a".to_owned(),
        block: BLOCK_ID.to_owned(),
        into: Place::Pane,
    };
    let outcome = Outcome::Resumed(resumed);
    assert_eq!(
        shown(&outcome).0.trim_end(),
        format!("Resumed {SESSION_ID} in pane {BLOCK_ID}")
    );
    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .expect("an outcome serializes");
    let json: serde_json::Value = serde_json::from_str(json.text()).expect("the output is JSON");
    assert_eq!(json["outcome"], "resumed");
    assert_eq!(json["into"], "pane");
    assert_eq!(json["block"], BLOCK_ID);
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn completion_prints_a_registration_script_for_rawr() {
    let cli = Cli::try_parse_from(["rawr", "completion", "zsh"]).expect("completion zsh parses");
    let Some(Command::Completion(command)) = cli.command else {
        panic!("completion zsh is the completion verb");
    };
    let outcome = Outcome::Completion(command.script("rawr").expect("the script renders"));
    let (text, _) = shown(&outcome);
    assert!(text.contains("rawr"), "{text}");
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn locate_prefers_newest_existing_transcript_and_falls_back_to_catalog() {
    let claude = fixtures!("claude");
    let shop: SessionId = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21"
        .parse()
        .expect("valid uuid");
    let found = locate(
        fixtures!("locate/missing-newest").path(),
        claude.path(),
        &shop,
    )
    .unwrap();
    assert_eq!(
        found.block,
        Some(BlockId::try_new("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f12").unwrap())
    );
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
    assert!(found.transcript.exists(), "{}", found.transcript.display());

    let fallback = locate(fixtures!("locate/none-exist").path(), claude.path(), &shop).unwrap();
    assert_eq!(
        fallback.block,
        Some(BlockId::try_new("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f21").unwrap())
    );
    assert_eq!(fallback.cwd, PathBuf::from("/work/shop"));
    assert_eq!(
        fallback.transcript,
        claude
            .path()
            .join("projects/-work-shop/5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21.jsonl")
    );

    let session: SessionId = SESSION_ID.parse().expect("valid uuid");
    let state_only = locate(fixtures!("state").path(), claude.path(), &session).unwrap();
    assert_eq!(
        state_only.block,
        Some(BlockId::try_new("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01").unwrap())
    );
    assert_eq!(state_only.cwd, PathBuf::from("/work/shop"));
}

#[rstest]
#[case::bare(&["rawr", "suspend"], ErrorKind::MissingRequiredArgument)]
#[case::target_with_idle(
    &["rawr", "suspend", "11111111-2222-4333-8444-555555555555", "--idle", "24h"],
    ErrorKind::ArgumentConflict,
)]
#[case::zero_idle(&["rawr", "suspend", "--idle", "0s"], ErrorKind::ValueValidation)]
#[case::idle_with_wait(&["rawr", "suspend", "--idle", "24h", "--wait"], ErrorKind::ArgumentConflict)]
fn suspend_cli_rejects_invalid_arguments(#[case] argv: &[&str], #[case] expected: ErrorKind) {
    let error = Cli::try_parse_from(argv).unwrap_err();
    assert_eq!(error.kind(), expected, "{argv:?}");
}

#[test]
fn suspend_cli_parses_target_and_idle_flags() {
    let single = Cli::try_parse_from([
        "rawr",
        "suspend",
        "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08",
        "--wait",
        "--dry-run",
        "--force",
    ])
    .unwrap();
    let Some(Command::Suspend(args)) = single.command else {
        panic!("expected Suspend command");
    };
    assert!(args.target.is_some());
    assert_eq!(args.idle, None);
    assert!(args.wait);
    assert!(args.dry_run);
    assert!(args.force);

    let batch = Cli::try_parse_from(["rawr", "suspend", "--idle", "24h", "--dry-run"]).unwrap();
    let Some(Command::Suspend(args)) = batch.command else {
        panic!("expected Suspend command");
    };
    assert_eq!(args.target, None);
    assert_eq!(args.idle, Some(Duration::from_hours(24)));
    assert!(args.dry_run);
    assert!(!args.force);
}
