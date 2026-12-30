//! rawr's config: `$XDG_CONFIG_HOME/rawr/config.yaml`, or
//! `~/.config/rawr/config.yaml`.
//!
//! ```yaml
//! history:
//!   per_pane: 5
//! restart:
//!   wait: 5m
//! drain:
//!   interrupt: 2m
//!   grace: 1m
//! suspend:
//!   after: 24h
//!   grace: 5s
//! files:
//!   open: [png, pdf]
//!   text: [md, rs, py]
//!   no_extension: text
//!   other: reveal
//!   reveal_runnable: true
//! ```
//!
//! Every key is optional, and an absent file holds the defaults
//! (`suspend.after` is omitted by default, so automatic suspension is opt-in).
//! `ctl-core`'s `input` loader reads the file, so a bad value is reported with
//! the file's name and the line it sits on.

use std::{
    env,
    io::ErrorKind,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, Result};
use ctl_core::input::Input;
use garde::{Error as GardeError, Validate};
use serde::{Deserialize, Deserializer, de::Error as DeError};

/// The seconds in each unit a duration may be written in.
const UNITS: [(char, u64); 4] = [('s', 1), ('m', 60), ('h', 3600), ('d', 86_400)];

/// The whole config file.
#[derive(Debug, Clone, Default, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Per-pane session history limits.
    #[garde(dive)]
    pub history: History,
    /// Restart wait settings.
    #[garde(skip)]
    pub restart: Restart,
    /// Drain timing settings.
    #[garde(skip)]
    pub drain: Drain,
    /// Idle session suspension settings.
    #[garde(dive)]
    pub suspend: Suspend,
    /// File-opening rules for the Files tab.
    #[garde(skip)]
    pub files: Files,
}

/// How many sessions each pane remembers.
#[derive(Debug, Clone, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub struct History {
    /// The most sessions one pane's index keeps.
    #[garde(custom(at_least_one))]
    pub per_pane: usize,
}

/// How long a restart waits.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Restart {
    /// How long a restart waits for the panes to settle.
    #[serde(deserialize_with = "positive_duration")]
    pub wait: Duration,
}

/// How long a drain waits on a session.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Drain {
    /// How long a busy session runs before its turn is cancelled.
    #[serde(deserialize_with = "positive_duration")]
    pub interrupt: Duration,
    /// How long a session with no rawr mod reads idle before it counts as
    /// settled.
    #[serde(deserialize_with = "positive_duration")]
    pub grace: Duration,
}

/// Settings for `rawr suspend` and optional `rawr daemon` auto-suspend.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Validate)]
#[serde(default, deny_unknown_fields)]
pub struct Suspend {
    /// Minimum conversation idle duration before `rawr daemon` automatically
    /// suspends an unfocused idle pane. Omitted (`None`) disables automatic
    /// suspension.
    #[serde(default, deserialize_with = "optional_positive_duration")]
    #[garde(custom(optional_non_zero_duration))]
    pub after: Option<Duration>,
    /// How long to wait after `SIGTERM` before sending `SIGKILL` to the
    /// foreground Claude Code process group. Defaults to 5 seconds.
    #[serde(deserialize_with = "positive_duration")]
    #[garde(custom(non_zero_duration))]
    pub grace: Duration,
}

/// How a click in the Files tab opens a file a session touched. Each list
/// contains file extensions, matched without regard to case, with or
/// without a leading dot.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Files {
    /// The extensions of files that open in their default app.
    pub open: Vec<String>,
    /// The extensions of files that open in a text editor, so that no handler
    /// can run them, as a `.py` file's would.
    pub text: Vec<String>,
    /// How a file with no extension opens.
    pub no_extension: Opening,
    /// How a file whose extension is in neither list opens.
    pub other: Opening,
    /// Whether a folder, which may be a bundle, or a file with an execute
    /// bit opens in its folder whatever its extension.
    pub reveal_runnable: bool,
}

/// How a file opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Opening {
    /// In its default app.
    Open,
    /// In a text editor.
    Text,
    /// Shown in its folder.
    Reveal,
}

/// The extensions of files the system only shows: images and PDF.
const OPEN: [&str; 11] = [
    "png", "jpg", "jpeg", "gif", "webp", "heic", "tif", "tiff", "bmp", "ico", "pdf",
];

/// The extensions of text and source files.
const TEXT: [&str; 62] = [
    "txt", "md", "markdown", "mdx", "rst", "adoc", "log", "csv", "tsv", "json", "jsonl", "yaml",
    "yml", "toml", "xml", "ini", "cfg", "conf", "lock", "diff", "patch", "rs", "go", "py", "rb",
    "js", "mjs", "cjs", "ts", "tsx", "jsx", "java", "kt", "swift", "c", "h", "cc", "cpp", "hpp",
    "m", "mm", "cs", "php", "pl", "lua", "sh", "bash", "zsh", "fish", "sql", "css", "scss", "html",
    "vue", "svelte", "nix", "tf", "proto", "graphql", "gradle", "dart", "zig",
];

impl Default for Files {
    fn default() -> Self {
        Self {
            open: OPEN.map(str::to_owned).to_vec(),
            text: TEXT.map(str::to_owned).to_vec(),
            no_extension: Opening::Text,
            other: Opening::Reveal,
            reveal_runnable: true,
        }
    }
}

impl Files {
    /// How a file with `extension` opens, or a file with no extension when
    /// it is `None`. An extension in both lists opens in its default app.
    #[must_use]
    pub fn opening_for(&self, extension: Option<&str>) -> Opening {
        let Some(extension) = extension else {
            return self.no_extension;
        };
        let listed = |extensions: &[String]| {
            extensions.iter().any(|listed| {
                listed
                    .trim_start_matches('.')
                    .eq_ignore_ascii_case(extension)
            })
        };
        if listed(&self.open) {
            Opening::Open
        } else if listed(&self.text) {
            Opening::Text
        } else {
            self.other
        }
    }
}

impl Default for History {
    fn default() -> Self {
        Self { per_pane: 5 }
    }
}

impl Default for Restart {
    fn default() -> Self {
        Self { wait: minutes(5) }
    }
}

impl Default for Drain {
    fn default() -> Self {
        Self {
            interrupt: minutes(2),
            grace: minutes(1),
        }
    }
}

impl Default for Suspend {
    fn default() -> Self {
        Self {
            after: None,
            grace: Duration::from_secs(5),
        }
    }
}

/// A rule for a count that must leave room for one.
#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde passes the value and the validation context by reference"
)]
fn at_least_one(count: &usize, _: &()) -> garde::Result {
    if *count == 0 {
        return Err(GardeError::new("must be at least 1"));
    }
    Ok(())
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "garde passes the value and the validation context by reference"
)]
fn non_zero_duration(value: &Duration, _: &()) -> garde::Result {
    if value.is_zero() {
        return Err(GardeError::new("must be longer than zero"));
    }
    Ok(())
}

#[expect(
    clippy::ref_option,
    clippy::trivially_copy_pass_by_ref,
    reason = "garde passes the value and the validation context by reference"
)]
fn optional_non_zero_duration(value: &Option<Duration>, _: &()) -> garde::Result {
    if let Some(duration) = value {
        non_zero_duration(duration, &())?;
    }
    Ok(())
}

const fn minutes(count: u64) -> Duration {
    Duration::from_secs(count * 60)
}

impl Config {
    /// Reads the config file in force, or holds the defaults when there is
    /// none.
    ///
    /// # Errors
    ///
    /// Fails when the file cannot be read or holds a bad value; the message
    /// names the file and the line.
    pub fn load() -> Result<Self> {
        Self::load_from(&path()?)
    }

    fn load_from(path: &Path) -> Result<Self> {
        match Input::open(path) {
            Ok(input) => Ok(input.load::<Self>()?),
            Err(error) if error.io_failure() == Some(ErrorKind::NotFound) => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }
}

/// Returns `$XDG_CONFIG_HOME` when set and non-empty, else `~/.config`.
///
/// # Errors
///
/// Fails when `XDG_CONFIG_HOME` is unset and no home directory is found.
pub fn config_home() -> Result<PathBuf> {
    match env::var_os("XDG_CONFIG_HOME") {
        Some(dir) if !dir.is_empty() => Ok(PathBuf::from(dir)),
        _ => Ok(env::home_dir()
            .context("no home directory")?
            .join(".config")),
    }
}

/// `$XDG_CONFIG_HOME/rawr/config.yaml`, or `~/.config/rawr/config.yaml`.
fn path() -> Result<PathBuf> {
    Ok(config_home()?.join("rawr/config.yaml"))
}

/// Reads a length of time written as whole seconds, minutes, hours, or days,
/// such as `90s`, `5m`, `2h`, or `1d`, and refuses zero and negative ones.
fn positive_duration<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Duration, D::Error> {
    let text = String::deserialize(deserializer)?;
    parse_positive_duration(&text).map_err(DeError::custom)
}

fn optional_positive_duration<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<Duration>, D::Error> {
    let text = Option::<String>::deserialize(deserializer)?;
    text.as_deref()
        .map(parse_positive_duration)
        .transpose()
        .map_err(DeError::custom)
}

/// Parses a positive duration string (`90s`, `5m`, `24h`, `2d`).
///
/// # Errors
///
/// Returns an error message when the unit is missing, the count is not a
/// positive whole number, or the duration overflows `u64` seconds.
pub fn parse_positive_duration(text: &str) -> Result<Duration, String> {
    let (digits, factor) = UNITS
        .iter()
        .find_map(|&(suffix, factor)| text.strip_suffix(suffix).map(|digits| (digits, factor)))
        .ok_or_else(|| format!("`{text}` needs a unit: write it as 90s, 5m, 2h or 1d"))?;
    if digits.starts_with('-') {
        return Err(format!("`{text}` must be longer than zero"));
    }
    let count: u64 = digits
        .parse()
        .map_err(|error| format!("`{text}` is not a whole number of units: {error}"))?;
    let seconds = count
        .checked_mul(factor)
        .ok_or_else(|| format!("`{text}` is too long"))?;
    match seconds {
        0 => Err(format!("`{text}` must be longer than zero")),
        seconds => Ok(Duration::from_secs(seconds)),
    }
}

#[cfg(test)]
mod tests;
