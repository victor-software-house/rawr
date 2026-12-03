mod commands;
mod go;
mod sessions;

use std::path::PathBuf;

use ctl_core::format;
use ctl_core::prelude::*;

use super::{Agent, Cli, Outcome};

fn shown(outcome: &Outcome) -> (String, Destination) {
    let captured = View::new(&format::PRETTY, ColorMode::Never)
        .capture(outcome)
        .expect("an outcome serializes");
    (captured.text().to_owned(), captured.stream())
}

#[test]
fn the_command_line_is_well_formed() {
    use clap::CommandFactory;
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
    use clap::Parser;
    let cli = Cli::try_parse_from(["rawr", "--startup"]).expect("--startup parses");
    assert!(cli.startup && cli.command.is_none());
    let _ = Cli::try_parse_from(["rawr", "--startup", "status"])
        .expect_err("--startup conflicts with a subcommand");
}

#[test]
fn in_rex_pane_requires_positive_rex_environment_and_no_ide_markers() {
    let rex = super::StartupEnv {
        term_program: Some("rex"),
        rex_block: Some("block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e"),
        rex_session: Some("session:0190a000-0000-7000-8000-00000000000a"),
        terminal_emulator: None,
        vscode_pid: None,
        cursor_agent: None,
    };
    assert!(super::in_rex_pane(&rex));
    assert!(super::in_rex_pane(&super::StartupEnv {
        term_program: Some("Rex"),
        ..rex
    }));
    assert!(!super::in_rex_pane(&super::StartupEnv {
        term_program: None,
        ..rex
    }));
    assert!(!super::in_rex_pane(&super::StartupEnv {
        term_program: Some("vscode"),
        ..rex
    }));
    assert!(!super::in_rex_pane(&super::StartupEnv {
        rex_block: None,
        ..rex
    }));
    assert!(!super::in_rex_pane(&super::StartupEnv {
        rex_block: Some(""),
        ..rex
    }));
    assert!(!super::in_rex_pane(&super::StartupEnv {
        rex_session: None,
        ..rex
    }));
    assert!(!super::in_rex_pane(&super::StartupEnv {
        terminal_emulator: Some("JetBrains-JediTerm"),
        ..rex
    }));
    assert!(!super::in_rex_pane(&super::StartupEnv {
        vscode_pid: Some("12345"),
        ..rex
    }));
    assert!(!super::in_rex_pane(&super::StartupEnv {
        cursor_agent: Some("1"),
        ..rex
    }));
}

#[test]
fn init_prints_guarded_shell_hook_for_bash_zsh_and_fish() {
    use clap::Parser;
    for shell in ["bash", "zsh", "fish"] {
        let cli = Cli::try_parse_from(["rawr", "init", shell]).expect("init parses");
        let Some(super::Command::Init(command)) = cli.command else {
            panic!("init is the init verb");
        };
        let outcome = super::init_script(&command).expect("init script renders");
        let (text, _) = shown(&outcome);
        assert!(text.contains("command rawr --startup"), "{shell}: {text}");
        for marker in [
            "TERM_PROGRAM",
            "rex",
            "REX_BLOCK",
            "REX_SESSION",
            "TERMINAL_EMULATOR",
            "VSCODE_PID",
            "CURSOR_AGENT",
        ] {
            assert!(text.contains(marker), "{shell} missing {marker}: {text}");
        }
        assert_eq!(outcome.exit_code(), 0);
    }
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
    assert_eq!(super::stand_in_title(&agent), "Fix checkout");
    agent.title.clear();
    assert_eq!(super::stand_in_title(&agent), "shop");
    agent.title = super::session::UNTITLED.to_owned();
    assert_eq!(super::stand_in_title(&agent), "shop");
}

#[test]
fn pick_and_find_are_gone() {
    use clap::Parser;
    use clap::error::ErrorKind;
    for verb in ["pick", "find"] {
        let error = Cli::try_parse_from(["rawr", verb]).expect_err("the verb is gone");
        assert_eq!(error.kind(), ErrorKind::InvalidSubcommand, "{verb}");
        assert_eq!(error.exit_code(), 2, "{verb}");
    }
}

#[test]
fn status_lists_panes_as_a_table_and_as_json() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["rawr", "status", "--format", "json"])
        .expect("status --format json parses");
    let Some(super::Command::Status(args)) = cli.command else {
        panic!("status is the status verb");
    };
    assert_eq!(args.output.format, Some(FormatName::JSON));

    let panes = vec![super::status::Row {
        pane: "work/shell".to_owned(),
        title: "Fix checkout".to_owned(),
        folder: "/work/shop".to_owned(),
        status: super::core_status::Status::NeedsInput,
        session: "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned(),
        block: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
    }];
    let outcome = Outcome::Status { panes };
    let (text, _) = shown(&outcome);
    for cell in [
        "Pane",
        "work/shell",
        "Fix checkout",
        "/work/shop",
        "Needs input",
    ] {
        assert!(text.contains(cell), "{cell} is missing from {text}");
    }
    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .expect("an outcome serializes");
    let json: serde_json::Value = serde_json::from_str(json.text()).expect("the output is JSON");
    assert_eq!(json["outcome"], "status");
    assert_eq!(json["panes"][0]["pane"], "work/shell");
    assert_eq!(json["panes"][0]["status"], "needs_input");
    assert_eq!(
        json["panes"][0]["session"],
        "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10"
    );
    assert_eq!(
        json["panes"][0]["block"],
        "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e"
    );
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn resume_takes_a_uuid_and_a_block_and_refuses_anything_else() {
    use clap::Parser;
    use clap::error::ErrorKind;
    let session = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
    let block = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";
    let cli = Cli::try_parse_from(["rawr", "resume", session, "--pane", block])
        .expect("a UUID and a block parse");
    let Some(super::Command::Resume(args)) = cli.command else {
        panic!("resume is the resume verb");
    };
    assert_eq!(args.session.expect("a session").as_str(), session);
    assert_eq!(args.placement.pane.expect("a pane").rex_id(), block);
    for argv in [
        &["rawr", "resume", "not-a-uuid"][..],
        &["rawr", "resume", session, "--pane", "nonsense"],
    ] {
        let error = Cli::try_parse_from(argv).expect_err("refused");
        assert_eq!(error.kind(), ErrorKind::ValueValidation, "{argv:?}");
    }
    for argv in [
        &["rawr", "resume", session, "--pane", block, "--tab"][..],
        &["rawr", "resume", session, "--exec", "--tab"],
    ] {
        let error = Cli::try_parse_from(argv).expect_err("refused");
        assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{argv:?}");
    }
    let error = Cli::try_parse_from(["rawr", "resume", "--tab"]).expect_err("refused");
    assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
}

#[test]
fn resume_all_takes_no_session_pane_tab_exec_or_show() {
    use clap::Parser;
    use clap::error::ErrorKind;
    let session = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
    let block = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";
    let cli = Cli::try_parse_from(["rawr", "resume", "--all"]).expect("--all parses alone");
    let Some(super::Command::Resume(args)) = cli.command else {
        panic!("resume is the resume verb");
    };
    assert!(args.all && args.session.is_none());
    for argv in [
        &["rawr", "resume", session, "--all"][..],
        &["rawr", "resume", "--all", "--pane", block],
        &["rawr", "resume", "--all", "--tab"],
        &["rawr", "resume", "--all", "--exec"],
        &["rawr", "resume", "--all", "--show"],
    ] {
        let error = Cli::try_parse_from(argv).expect_err("refused");
        assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{argv:?}");
    }
}

#[test]
fn status_sessions_parses_with_the_output_flags_and_no_arguments() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["rawr", "status", "--sessions", "--format", "json"])
        .expect("status --sessions --format json parses");
    let Some(super::Command::Status(args)) = cli.command else {
        panic!("status is the status verb");
    };
    assert!(args.sessions);
    assert_eq!(args.output.format, Some(FormatName::JSON));
    let _ = Cli::try_parse_from(["rawr", "status", "--sessions", "extra"])
        .expect_err("status rejects positional arguments");
    let cli = Cli::try_parse_from(["rawr", "status"]).expect("status parses alone");
    let Some(super::Command::Status(args)) = cli.command else {
        panic!("status is the status verb");
    };
    assert!(!args.sessions);
}

#[test]
fn held_is_an_unknown_subcommand() {
    use clap::Parser;
    use clap::error::ErrorKind;
    let error = Cli::try_parse_from(["rawr", "held"]).expect_err("refused");
    assert_eq!(error.kind(), ErrorKind::InvalidSubcommand);
}

#[test]
fn status_sessions_prints_each_recorded_session_as_json() {
    let state = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/state");
    let outcome = Outcome::Sessions {
        sessions: super::core_status::sessions::recorded(&state).expect("the fixture lists"),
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
                    "session": "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10",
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
    use super::resume::all::{Fate, Row};
    let row = |outcome, reason: Option<&str>| Row {
        session: Some("0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned()),
        block: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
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
    let resumed = super::resume::Resumed {
        session: "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned(),
        rex_session: "session:0190a000-0000-7000-8000-00000000000a".to_owned(),
        block: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
        into: super::resume::Place::Pane,
    };
    let outcome = Outcome::Resumed(resumed);
    assert_eq!(
        shown(&outcome).0.trim_end(),
        "Resumed 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10 in pane block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e"
    );
    let json = View::new(&format::JSON, ColorMode::Never)
        .capture(&outcome)
        .expect("an outcome serializes");
    let json: serde_json::Value = serde_json::from_str(json.text()).expect("the output is JSON");
    assert_eq!(json["outcome"], "resumed");
    assert_eq!(json["into"], "pane");
    assert_eq!(json["block"], "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e");
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn completion_prints_a_registration_script_for_rawr() {
    use clap::Parser;
    let cli = Cli::try_parse_from(["rawr", "completion", "zsh"]).expect("completion zsh parses");
    let Some(super::Command::Completion(command)) = cli.command else {
        panic!("completion zsh is the completion verb");
    };
    let outcome = Outcome::Completion(command.script("rawr").expect("the script renders"));
    let (text, _) = shown(&outcome);
    assert!(text.contains("rawr"), "{text}");
    assert_eq!(outcome.exit_code(), 0);
}

#[test]
fn locate_prefers_newest_existing_transcript_and_falls_back_to_catalog() {
    use rawr_core::index::BlockId;
    use rawr_core::session::{SessionId, locate};

    let fixture = |folder: &str| {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("testdata")
            .join(folder)
    };
    let shop: SessionId = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21"
        .parse()
        .expect("valid uuid");
    let found = locate(&fixture("locate/missing-newest"), &fixture("claude"), &shop).unwrap();
    assert_eq!(
        found.block,
        Some(BlockId::try_new("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f12").unwrap())
    );
    assert_eq!(found.cwd, PathBuf::from("/work/shop"));
    assert!(found.transcript.exists(), "{}", found.transcript.display());

    let claude = fixture("claude");
    let fallback = locate(&fixture("locate/none-exist"), &claude, &shop).unwrap();
    assert_eq!(
        fallback.block,
        Some(BlockId::try_new("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f21").unwrap())
    );
    assert_eq!(fallback.cwd, PathBuf::from("/work/shop"));
    assert_eq!(
        fallback.transcript,
        claude.join("projects/-work-shop/5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21.jsonl")
    );

    let session: SessionId = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10"
        .parse()
        .expect("valid uuid");
    let state_only = locate(&fixture("state"), &claude, &session).unwrap();
    assert_eq!(
        state_only.block,
        Some(BlockId::try_new("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01").unwrap())
    );
    assert_eq!(state_only.cwd, PathBuf::from("/work/shop"));
}

#[test]
fn suspend_cli_parses_target_idle_flags_and_rejects_bare_invocation() {
    use std::time::Duration;

    use clap::Parser;

    assert!(Cli::try_parse_from(["rawr", "suspend"]).is_err());
    assert!(
        Cli::try_parse_from([
            "rawr",
            "suspend",
            "11111111-2222-4333-8444-555555555555",
            "--idle",
            "24h",
        ])
        .is_err()
    );
    assert!(Cli::try_parse_from(["rawr", "suspend", "--idle", "0s"]).is_err());
    assert!(Cli::try_parse_from(["rawr", "suspend", "--idle", "24h", "--wait"]).is_err());

    let single = Cli::try_parse_from([
        "rawr",
        "suspend",
        "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08",
        "--wait",
        "--dry-run",
        "--force",
    ])
    .unwrap();
    let Some(super::Command::Suspend(args)) = single.command else {
        panic!("expected Suspend command");
    };
    assert!(args.target.is_some());
    assert_eq!(args.idle, None);
    assert!(args.wait);
    assert!(args.dry_run);
    assert!(args.force);

    let batch = Cli::try_parse_from(["rawr", "suspend", "--idle", "24h", "--dry-run"]).unwrap();
    let Some(super::Command::Suspend(args)) = batch.command else {
        panic!("expected Suspend command");
    };
    assert_eq!(args.target, None);
    assert_eq!(args.idle, Some(Duration::from_secs(24 * 3600)));
    assert!(args.dry_run);
    assert!(!args.force);
}
