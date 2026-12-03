//! Hermetic subprocess runner and fixture helpers for `rawr` integration tests.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

/// Environment variables cleared before running `rawr` so tests stay hermetic
/// inside an agent shell or Rex pane.
const STRIPPED_ENV: [&str; 15] = [
    "CLICOLOR",
    "CLICOLOR_FORCE",
    "FORCE_COLOR",
    "NO_COLOR",
    "COLORTERM",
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
    let mut command = Command::new(env!("CARGO_BIN_EXE_rawr"));
    for key in STRIPPED_ENV {
        command.env_remove(key);
    }
    command
}

/// Returns the absolute path to `crates/rawr-cli/testdata/<subpath>`.
pub(crate) fn testdata(subpath: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(subpath)
}

/// Replaces the absolute `testdata/` root with `<TESTDATA>` so JSON snapshots
/// stay identical across machines and operating systems.
pub(crate) fn normalize_testdata(text: &str) -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("testdata");
    text.replace(&root.display().to_string(), "<TESTDATA>")
}

/// Runs `command` and returns `(status_ok, stdout_utf8, stderr_utf8)`.
pub(crate) fn run(command: &mut Command) -> (Output, String, String) {
    let output = command.output().expect("spawn rawr binary");
    let stdout = String::from_utf8(output.stdout.clone()).expect("stdout is UTF-8");
    let stderr = String::from_utf8(output.stderr.clone()).expect("stderr is UTF-8");
    (output, stdout, stderr)
}
