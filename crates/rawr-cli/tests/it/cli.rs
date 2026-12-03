//! End-to-end `rawr` subprocess contract tests and `insta` snapshots.

use std::path::PathBuf;
use std::{env, fs, process};

use crate::common::{normalize_testdata, rawr, run, testdata};

/// Recorded session in `testdata/claude/projects/-work-shop/`.
const SHOP_SESSION: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";

/// Creates a temporary `$XDG_STATE_HOME` whose `rawr/` directory mirrors
/// `testdata/state/`.
fn state_home(name: &str) -> PathBuf {
    let home = env::temp_dir().join(format!("rawr-it-{name}-{}", process::id()));
    let _ = fs::remove_dir_all(&home);
    let rawr_dir = home.join("rawr");
    fs::create_dir_all(&rawr_dir).expect("create state dir");
    for entry in fs::read_dir(testdata("state")).expect("list testdata/state") {
        let entry = entry.expect("dir entry");
        fs::copy(entry.path(), rawr_dir.join(entry.file_name())).expect("copy state fixture");
    }
    home
}

#[test]
fn json_commands_emit_no_ansi_under_forced_color() {
    let state = state_home("no-ansi");
    let claude = testdata("claude");

    let cases: [(&str, &[&str], bool); 4] = [
        (
            "status-sessions",
            &["status", "--sessions", "--format", "json"],
            true,
        ),
        ("search", &["search", "checkout", "--format", "json"], true),
        ("show", &["show", SHOP_SESSION, "--format", "json"], true),
        (
            "parse-error",
            &["--unknown-flag", "--format", "json"],
            false,
        ),
    ];

    for (label, args, expect_success) in cases {
        let mut cmd = rawr();
        cmd.args(args)
            .env("XDG_STATE_HOME", &state)
            .env("CLAUDE_CONFIG_DIR", &claude)
            .env("CLICOLOR_FORCE", "1")
            .env("FORCE_COLOR", "3")
            .env("COLORTERM", "truecolor");
        let (output, stdout, stderr) = run(&mut cmd);
        assert_eq!(
            output.status.success(),
            expect_success,
            "{label}: stdout={stdout:?} stderr={stderr:?}"
        );
        assert!(
            !stdout.as_bytes().contains(&0x1b),
            "{label}: stdout leaked ESC byte: {stdout:?}"
        );
        assert!(
            !stderr.as_bytes().contains(&0x1b),
            "{label}: stderr leaked ESC byte: {stderr:?}"
        );
    }

    let _ = fs::remove_dir_all(&state);
}

#[test]
fn startup_exits_silently_outside_rex_panes() {
    let state = state_home("startup-guard");
    let block = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01";
    let session = "session:0190a000-0000-7000-8000-00000000000a";

    let cases: [(&str, &[(&str, &str)]); 5] = [
        (
            "missing-term-program",
            &[("REX_BLOCK", block), ("REX_SESSION", session)],
        ),
        (
            "iterm",
            &[
                ("TERM_PROGRAM", "iTerm.app"),
                ("REX_BLOCK", block),
                ("REX_SESSION", session),
            ],
        ),
        (
            "jetbrains-jediterm",
            &[
                ("TERM_PROGRAM", "rex"),
                ("TERMINAL_EMULATOR", "JetBrains-JediTerm"),
                ("REX_BLOCK", block),
                ("REX_SESSION", session),
            ],
        ),
        (
            "vscode",
            &[
                ("TERM_PROGRAM", "rex"),
                ("VSCODE_PID", "4242"),
                ("REX_BLOCK", block),
                ("REX_SESSION", session),
            ],
        ),
        (
            "cursor-agent",
            &[
                ("TERM_PROGRAM", "rex"),
                ("CURSOR_AGENT", "1"),
                ("REX_BLOCK", block),
                ("REX_SESSION", session),
            ],
        ),
    ];

    for (label, envs) in cases {
        let mut cmd = rawr();
        cmd.arg("--startup").env("XDG_STATE_HOME", &state);
        for (key, value) in envs {
            cmd.env(key, value);
        }
        let (output, stdout, stderr) = run(&mut cmd);
        assert!(
            output.status.success(),
            "{label}: expected exit 0, got {:?}",
            output.status
        );
        assert!(stdout.is_empty(), "{label}: unexpected stdout: {stdout:?}");
        assert!(stderr.is_empty(), "{label}: unexpected stderr: {stderr:?}");
    }

    let _ = fs::remove_dir_all(&state);
}

#[test]
fn init_scripts_match_snapshots() {
    for shell in ["bash", "zsh", "fish"] {
        let mut cmd = rawr();
        cmd.args(["init", shell]);
        let (output, stdout, stderr) = run(&mut cmd);
        assert!(output.status.success(), "{shell}: stderr={stderr:?}");
        assert!(stderr.is_empty(), "{shell}: unexpected stderr={stderr:?}");
        insta::assert_snapshot!(format!("init_{shell}"), stdout);
    }
}

#[test]
fn status_sessions_json_matches_snapshot() {
    let state = state_home("status-sessions-snap");
    let mut cmd = rawr();
    cmd.args(["status", "--sessions", "--format", "json"])
        .env("XDG_STATE_HOME", &state);
    let (output, stdout, stderr) = run(&mut cmd);
    assert!(output.status.success(), "stderr={stderr:?}");
    assert!(stderr.is_empty(), "unexpected stderr={stderr:?}");
    insta::assert_snapshot!("status_sessions_json", stdout);
    let _ = fs::remove_dir_all(&state);
}

#[test]
fn search_json_matches_snapshot() {
    let state = state_home("search-snap");
    let claude = testdata("claude");
    let mut cmd = rawr();
    cmd.args(["search", "checkout", "--format", "json"])
        .env("XDG_STATE_HOME", &state)
        .env("CLAUDE_CONFIG_DIR", &claude);
    let (output, stdout, stderr) = run(&mut cmd);
    assert!(output.status.success(), "stderr={stderr:?}");
    assert!(stderr.is_empty(), "unexpected stderr={stderr:?}");
    insta::assert_snapshot!("search_json", normalize_testdata(&stdout));
    let _ = fs::remove_dir_all(&state);
}

#[test]
fn show_json_matches_snapshot() {
    let state = state_home("show-snap");
    let claude = testdata("claude");
    let mut cmd = rawr();
    cmd.args(["show", SHOP_SESSION, "--format", "json"])
        .env("XDG_STATE_HOME", &state)
        .env("CLAUDE_CONFIG_DIR", &claude);
    let (output, stdout, stderr) = run(&mut cmd);
    assert!(output.status.success(), "stderr={stderr:?}");
    assert!(stderr.is_empty(), "unexpected stderr={stderr:?}");
    insta::assert_snapshot!("show_json", normalize_testdata(&stdout));
    let _ = fs::remove_dir_all(&state);
}
