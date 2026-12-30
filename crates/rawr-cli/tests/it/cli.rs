//! End-to-end `rawr` subprocess contract tests and `insta` snapshots.

use ctl_fixture::{fixtures, run_json_under_forced_color, suite};
use insta::{Settings, assert_snapshot};
use rstest::rstest;

use crate::common::{normalize_testdata, rawr, run, stage_state};

/// Recorded session in `tests/fixtures/claude/projects/-work-shop/`.
const SHOP_SESSION: &str = "5e2a7c10-93b4-4d68-a1f5-7c0e4b9d3a21";
const BLOCK: &str = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01";
const SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExpectExit {
    Success,
    Failure,
}

#[rstest]
#[case::status_sessions(&["status", "--sessions", "--format", "json"], ExpectExit::Success)]
#[case::search(&["search", "checkout", "--format", "json"], ExpectExit::Success)]
#[case::show(&["show", SHOP_SESSION, "--format", "json"], ExpectExit::Success)]
#[case::parse_error(&["--unknown-flag", "--format", "json"], ExpectExit::Failure)]
fn json_commands_emit_no_ansi_under_forced_color(
    #[case] args: &[&str],
    #[case] expected: ExpectExit,
) {
    let suite = suite!();
    let state = stage_state(&suite);
    let claude = fixtures!("claude");
    let mut cmd = rawr();
    cmd.args(args)
        .env("XDG_STATE_HOME", state.path())
        .env("CLAUDE_CONFIG_DIR", claude.path());
    let output = run_json_under_forced_color(&mut cmd);
    let stdout = String::from_utf8(output.stdout).expect("stdout is UTF-8");
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    let actual = if output.status.success() { ExpectExit::Success } else { ExpectExit::Failure };
    assert_eq!(actual, expected, "stdout={stdout:?} stderr={stderr:?}");
}

#[rstest]
#[case::missing_term_program(&[("REX_BLOCK", BLOCK), ("REX_SESSION", SESSION)])]
#[case::iterm(&[
    ("TERM_PROGRAM", "iTerm.app"),
    ("REX_BLOCK", BLOCK),
    ("REX_SESSION", SESSION),
])]
#[case::jetbrains_jediterm(&[
    ("TERM_PROGRAM", "rex"),
    ("TERMINAL_EMULATOR", "JetBrains-JediTerm"),
    ("REX_BLOCK", BLOCK),
    ("REX_SESSION", SESSION),
])]
#[case::vscode(&[
    ("TERM_PROGRAM", "rex"),
    ("VSCODE_PID", "4242"),
    ("REX_BLOCK", BLOCK),
    ("REX_SESSION", SESSION),
])]
#[case::cursor_agent(&[
    ("TERM_PROGRAM", "rex"),
    ("CURSOR_AGENT", "1"),
    ("REX_BLOCK", BLOCK),
    ("REX_SESSION", SESSION),
])]
fn startup_exits_silently_outside_rex_panes(#[case] envs: &[(&str, &str)]) {
    let suite = suite!();
    let state = stage_state(&suite);
    let mut cmd = rawr();
    cmd.arg("--startup").env("XDG_STATE_HOME", state.path());
    for &(key, value) in envs {
        cmd.env(key, value);
    }
    let (output, stdout, stderr) = run(&mut cmd);
    assert!(
        output.status.success(),
        "expected exit 0, got {:?}",
        output.status
    );
    assert!(stdout.is_empty(), "unexpected stdout: {stdout:?}");
    assert!(stderr.is_empty(), "unexpected stderr: {stderr:?}");
}

#[rstest]
#[case::bash("bash")]
#[case::zsh("zsh")]
#[case::fish("fish")]
fn init_scripts_match_snapshots(#[case] shell: &str) {
    let mut cmd = rawr();
    cmd.args(["init", shell]);
    let (output, stdout, stderr) = run(&mut cmd);
    assert!(output.status.success(), "{shell}: stderr={stderr:?}");
    assert!(stderr.is_empty(), "{shell}: unexpected stderr={stderr:?}");
    let mut settings = Settings::clone_current();
    settings.set_prepend_module_to_snapshot(false);
    let _guard = settings.bind_to_scope();
    assert_snapshot!(format!("it__cli__init_{shell}"), stdout);
}

#[test]
fn status_sessions_json_matches_snapshot() {
    let suite = suite!();
    let state = stage_state(&suite);
    let mut cmd = rawr();
    cmd.args(["status", "--sessions", "--format", "json"])
        .env("XDG_STATE_HOME", state.path());
    let (output, stdout, stderr) = run(&mut cmd);
    assert!(output.status.success(), "stderr={stderr:?}");
    assert!(stderr.is_empty(), "unexpected stderr={stderr:?}");
    assert_snapshot!("status_sessions_json", stdout);
}

#[test]
fn search_json_matches_snapshot() {
    let suite = suite!();
    let state = stage_state(&suite);
    let claude = fixtures!("claude");
    let mut cmd = rawr();
    cmd.args(["search", "checkout", "--format", "json"])
        .env("XDG_STATE_HOME", state.path())
        .env("CLAUDE_CONFIG_DIR", claude.path());
    let (output, stdout, stderr) = run(&mut cmd);
    assert!(output.status.success(), "stderr={stderr:?}");
    assert!(stderr.is_empty(), "unexpected stderr={stderr:?}");
    assert_snapshot!("search_json", normalize_testdata(&stdout));
}

#[test]
fn show_json_matches_snapshot() {
    let suite = suite!();
    let state = stage_state(&suite);
    let claude = fixtures!("claude");
    let mut cmd = rawr();
    cmd.args(["show", SHOP_SESSION, "--format", "json"])
        .env("XDG_STATE_HOME", state.path())
        .env("CLAUDE_CONFIG_DIR", claude.path());
    let (output, stdout, stderr) = run(&mut cmd);
    assert!(output.status.success(), "stderr={stderr:?}");
    assert!(stderr.is_empty(), "unexpected stderr={stderr:?}");
    assert_snapshot!("show_json", normalize_testdata(&stdout));
}
