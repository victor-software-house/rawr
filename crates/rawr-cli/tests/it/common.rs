//! Hermetic subprocess runner and fixture helpers for `rawr` integration tests.

use std::process::{Command, Output};

use ctl_fixture::{Root, Suite, cli_command, fixtures};

/// Additional ambient environment variables cleared before running `rawr` so
/// tests stay hermetic inside an agent shell or Rex pane.
const RAWR_ENV: [&str; 10] = [
    "TERM_PROGRAM",
    "REX_BLOCK",
    "REX_SESSION",
    "REX_SOCKET",
    "TERMINAL_EMULATOR",
    "VSCODE_PID",
    "CURSOR_AGENT",
    "XDG_STATE_HOME",
    "XDG_CONFIG_HOME",
    "CLAUDE_CONFIG_DIR",
];

/// Returns a [`Command`] for the compiled `rawr` binary with ambient colour,
/// terminal, Rex, and XDG variables stripped.
pub(crate) fn rawr() -> Command {
    let mut command = cli_command(env!("CARGO_BIN_EXE_rawr"));
    for key in RAWR_ENV {
        command.env_remove(key);
    }
    command
}

/// Stages a temporary `$XDG_STATE_HOME` whose `rawr/` directory mirrors
/// `tests/fixtures/state/`.
pub(crate) fn stage_state(suite: &Suite) -> Root<'_> {
    let root = suite.scenario("state");
    root.copy_fixture_dir_to(fixtures!("state"), "rawr");
    root
}

/// Replaces the absolute `tests/fixtures/` root with `<TESTDATA>` so JSON
/// snapshots stay identical across machines and operating systems.
pub(crate) fn normalize_testdata(text: &str) -> String {
    let root = fixtures!();
    text.replace(&root.path().display().to_string(), "<TESTDATA>")
}

/// Runs `command` and returns `(output, stdout_utf8, stderr_utf8)`.
#[expect(clippy::expect_used, reason = "integration test runner helper")]
pub(crate) fn run(command: &mut Command) -> (Output, String, String) {
    let output = command.output().expect("spawn rawr binary");
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8");
    let stderr = String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8");
    (output, stdout, stderr)
}
