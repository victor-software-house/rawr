//! `setup claude`: add the `SessionStart` hook that runs `rawr record` to
//! Claude Code's user settings, once, and only when asked. `setup rex`:
//! write `rawr.lua` beside Rex's `init.lua`, and require it there once.

use std::{
    env,
    fs::{self, OpenOptions, Permissions},
    io::{ErrorKind, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    process,
};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::{Map, Value, json};

use crate::config::config_home;

/// The command the hook runs. Any hook command that contains it counts as
/// the hook, so a guarded form such as `command -v rawr && rawr record` is
/// not added twice.
pub const RECORD: &str = "rawr record";

/// What `setup claude` did to the settings file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    /// The hook was added.
    Added,
    /// The hook is missing; a dry run left it so.
    WouldAdd,
    /// A hook already runs `rawr record`.
    Unchanged,
}

/// Whether [`claude`] writes the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Apply changes on disk.
    Write,
    /// Report what would change without modifying files.
    DryRun,
}

/// Claude Code's user settings file inside its configuration folder.
#[must_use]
pub fn settings_path(claude: &Path) -> PathBuf {
    claude.join("settings.json")
}

/// Adds the hook to the settings at `path` unless one already runs
/// `rawr record`, keeping every other setting and its order. A missing file
/// is created.
///
/// # Errors
///
/// Fails when the file cannot be read or written, is not a JSON object, or
/// holds `hooks` or `hooks.SessionStart` in a shape Claude Code does not use.
pub fn claude(path: &Path, mode: Mode) -> Result<Change> {
    let mut settings = match fs::read_to_string(path) {
        Ok(text) => serde_json::from_str::<Value>(&text)
            .with_context(|| format!("parse {}", path.display()))?,
        Err(error) if error.kind() == ErrorKind::NotFound => Value::Object(Map::new()),
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    };
    let Value::Object(root) = &mut settings else {
        bail!("{} does not hold a JSON object", path.display());
    };
    let starts = session_start(root).with_context(|| format!("read {}", path.display()))?;
    match (starts.iter().any(runs_record), mode) {
        (true, Mode::Write | Mode::DryRun) => Ok(Change::Unchanged),
        (false, Mode::DryRun) => Ok(Change::WouldAdd),
        (false, Mode::Write) => {
            starts.push(json!({
                "hooks": [{ "type": "command", "command": RECORD, "timeout": 10 }]
            }));
            let mut text =
                serde_json::to_string_pretty(&settings).context("encode the settings")?;
            text.push('\n');
            write(path, &text)?;
            Ok(Change::Added)
        }
    }
}

/// The line `setup rex` adds to `init.lua`.
pub const REQUIRE: &str = r#"require("rawr")"#;

/// Rex's configuration file: `REX_CONFIG`, else `rex/init.lua` under
/// `$XDG_CONFIG_HOME` or `~/.config`.
///
/// # Errors
///
/// Fails when neither variable is set and there is no home directory.
pub fn rex_init() -> Result<PathBuf> {
    if let Some(path) = env::var_os("REX_CONFIG").filter(|path| !path.is_empty()) {
        return Ok(PathBuf::from(path));
    }
    Ok(config_home()?.join("rex/init.lua"))
}

/// The module `setup rex` writes, beside `init`, where Lua's `require`
/// finds it.
#[must_use]
pub fn rex_module(init: &Path) -> PathBuf {
    init.with_file_name("rawr.lua")
}

/// Writes `lua` to `rawr.lua` beside `init` unless it holds that text, and
/// appends [`REQUIRE`] to `init` unless a line already requires `rawr`.
/// Missing files are created.
///
/// # Errors
///
/// Fails when either file cannot be read or written.
pub fn rex(init: &Path, lua: &str, mode: Mode) -> Result<Change> {
    let module = rex_module(init);
    let current = read_optional(&module)?;
    let config = read_optional(init)?.unwrap_or_default();
    let fresh = current.as_deref() == Some(lua);
    let required = config.lines().any(requires_rawr);
    match (fresh && required, mode) {
        (true, Mode::Write | Mode::DryRun) => Ok(Change::Unchanged),
        (false, Mode::DryRun) => Ok(Change::WouldAdd),
        (false, Mode::Write) => {
            if !fresh {
                write(&module, lua)?;
            }
            if !required {
                let mut text = config;
                if !text.is_empty() && !text.ends_with('\n') {
                    text.push('\n');
                }
                text.push_str(REQUIRE);
                text.push('\n');
                write(init, &text)?;
            }
            Ok(Change::Added)
        }
    }
}

/// The text of `path`, or `None` when it does not exist.
fn read_optional(path: &Path) -> Result<Option<String>> {
    match fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
    }
}

/// Whether a Lua line requires the module `rawr`, in any of the call forms
/// Lua allows, outside a comment.
fn requires_rawr(line: &str) -> bool {
    let code: String = line
        .split("--")
        .next()
        .unwrap_or_default()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    [
        r#"require("rawr")"#,
        r#"require"rawr""#,
        "require('rawr')",
        "require'rawr'",
    ]
    .iter()
    .any(|form| code.contains(form))
}

/// The `hooks.SessionStart` list, created empty when missing.
fn session_start(root: &mut Map<String, Value>) -> Result<&mut Vec<Value>> {
    let hooks = root
        .entry("hooks")
        .or_insert_with(|| Value::Object(Map::new()));
    let Value::Object(hooks) = hooks else {
        bail!("`hooks` is not an object");
    };
    let starts = hooks
        .entry("SessionStart")
        .or_insert_with(|| Value::Array(Vec::new()));
    let Value::Array(starts) = starts else {
        bail!("`hooks.SessionStart` is not a list");
    };
    Ok(starts)
}

/// Whether a `SessionStart` entry holds a command hook that runs `rawr
/// record`.
fn runs_record(entry: &Value) -> bool {
    entry
        .get("hooks")
        .and_then(Value::as_array)
        .is_some_and(|hooks| {
            hooks.iter().any(|hook| {
                hook.get("command")
                    .and_then(Value::as_str)
                    .is_some_and(|command| command.contains(RECORD))
            })
        })
}

/// Writes `text` beside the file `path` resolves to and renames it over
/// that file, so a reader never sees half a file. A symlink at `path`, as
/// dotfile managers make, stays a symlink, and the file keeps its
/// permissions.
fn write(path: &Path, text: &str) -> Result<()> {
    let target = resolve(path)?;
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    }
    let mode = fs::metadata(&target).map_or(0o600, |meta| meta.permissions().mode() & 0o7777);
    let mut staged = target.file_name().unwrap_or_default().to_os_string();
    staged.push(format!(".rawr-{}", process::id()));
    let staged = target.with_file_name(staged);
    let written = stage(&staged, text, mode).and_then(|()| {
        fs::rename(&staged, &target).with_context(|| format!("replace {}", target.display()))
    });
    if written.is_err() {
        let _ = fs::remove_file(&staged);
    }
    written
}

/// The file the settings live in: `path`, or what a symlink at `path` points
/// to, even when that file does not exist yet.
fn resolve(path: &Path) -> Result<PathBuf> {
    match fs::canonicalize(path) {
        Ok(target) => Ok(target),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let dir = path.parent().unwrap_or_else(|| Path::new(""));
            Ok(fs::read_link(path).map_or_else(|_| path.to_owned(), |link| dir.join(link)))
        }
        Err(error) => Err(error).with_context(|| format!("resolve {}", path.display())),
    }
}

/// Writes `text` to a new file at `staged` that only `mode` lets anyone read,
/// from its first byte: the settings can hold API keys.
fn stage(staged: &Path, text: &str, mode: u32) -> Result<()> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(staged)
        .with_context(|| format!("create {}", staged.display()))?;
    file.write_all(text.as_bytes())
        .with_context(|| format!("write {}", staged.display()))?;
    file.set_permissions(Permissions::from_mode(mode))
        .with_context(|| format!("set the permissions of {}", staged.display()))
}

#[cfg(test)]
mod tests;
