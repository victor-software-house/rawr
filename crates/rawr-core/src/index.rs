//! The pane index: one JSON file per Rex block, listing the Claude sessions
//! that last ran in that pane, newest first.

use std::collections::HashSet;
use std::hash::BuildHasher;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{env, fs};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// How long a session may go without a transcript file before the index drops
/// it, so one that has not written its first message yet stays.
const NO_TRANSCRIPT: Duration = Duration::from_hours(24);

/// How far before its listing `prune` starts keeping new files. Linux stamps
/// a file's mtime from a coarse clock that can lag the clock
/// [`SystemTime::now`] reads by a few milliseconds, so a file saved just after
/// the listing could otherwise look older than it. A stale file written in
/// this second goes at the next prune.
pub const MTIME_SLACK: Duration = Duration::from_secs(1);

/// A Rex block ID, such as `block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct BlockId(String);

impl BlockId {
    /// Parses a block ID, with or without its `block:` prefix, refusing
    /// anything that could escape the index directory as a file name.
    ///
    /// # Errors
    ///
    /// Fails when `raw` is empty or contains characters outside ASCII hex
    /// digits and hyphens.
    pub fn try_new(raw: &str) -> Result<Self> {
        let id = raw.strip_prefix("block:").unwrap_or(raw);
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-') {
            bail!("not a Rex block id: {raw}");
        }
        Ok(Self(id.to_owned()))
    }

    /// File name for this block's JSON index entry.
    #[must_use]
    pub fn file_name(&self) -> String {
        format!("{}.json", self.0)
    }

    /// The ID without its `block:` prefix, safe in a file name.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The ID as the Rex server writes it, with its `block:` prefix.
    #[must_use]
    pub fn rex_id(&self) -> String {
        format!("block:{}", self.0)
    }
}

/// The part of Claude Code's `SessionStart` hook input that `record` keeps.
#[derive(Debug, Deserialize)]
pub struct HookInput {
    session_id: String,
    transcript_path: PathBuf,
    cwd: PathBuf,
}

impl HookInput {
    /// The entry for this session, recorded at `recorded_at`.
    #[must_use]
    pub fn into_entry(self, recorded_at: u64) -> Entry {
        Entry {
            session_id: self.session_id,
            transcript: self.transcript_path,
            cwd: self.cwd,
            recorded_at,
            transcript_seen: false,
        }
    }
}

/// One Claude session that ran in a pane.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// Claude session UUID.
    pub session_id: String,
    /// The folder the session started in; `claude --resume` finds the
    /// session through it.
    pub cwd: PathBuf,
    /// Path to the session's JSONL transcript file.
    pub transcript: PathBuf,
    /// Seconds since the Unix epoch when `record` stored the entry; 0 in a
    /// file written before the field existed.
    #[serde(default)]
    pub recorded_at: u64,
    /// Whether rawr has found the transcript file; a transcript that was
    /// seen and is gone was swept by Claude Code.
    #[serde(default)]
    pub transcript_seen: bool,
}

/// The sessions of one pane, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaneIndex {
    entries: Vec<Entry>,
}

impl PaneIndex {
    /// Reads a pane's index; a pane with no file has an empty one.
    ///
    /// # Errors
    ///
    /// Fails when an existing index file cannot be read or parsed.
    pub fn load(dir: &Path, block: &BlockId) -> Result<Self> {
        let path = dir.join(block.file_name());
        match fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).with_context(|| format!("parse {}", path.display()))
            }
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error).with_context(|| format!("read {}", path.display())),
        }
    }

    /// Writes the index through a temporary file, so a reader never sees a
    /// partial one.
    ///
    /// # Errors
    ///
    /// Fails when the state directory or file cannot be written.
    pub fn save(&self, dir: &Path, block: &BlockId) -> Result<()> {
        fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
        let path = dir.join(block.file_name());
        let temporary = dir.join(format!(".{}.tmp", block.file_name()));
        let bytes = serde_json::to_vec_pretty(self)?;
        fs::write(&temporary, bytes).with_context(|| format!("write {}", temporary.display()))?;
        fs::rename(&temporary, &path).with_context(|| format!("replace {}", path.display()))
    }

    /// Puts a session first, dropping its older entry and anything past
    /// `per_pane` sessions.
    pub fn add(&mut self, mut entry: Entry, per_pane: usize) {
        if let Some(old) = self
            .entries
            .iter()
            .find(|e| e.session_id == entry.session_id)
        {
            entry.transcript_seen |= old.transcript_seen && old.transcript == entry.transcript;
        }
        self.entries.retain(|e| e.session_id != entry.session_id);
        self.entries.insert(0, entry);
        self.entries.truncate(per_pane);
    }

    /// Marks each entry whose transcript file exists as seen, and drops an
    /// entry whose transcript was seen and is gone, or that has had no
    /// transcript for more than 24 hours since it was recorded. `now` is
    /// seconds since the Unix epoch.
    ///
    /// A transcript that cannot be checked, such as behind an unreadable
    /// folder, counts as present: nothing is dropped on a guess.
    pub fn prune_missing(&mut self, now: u64) {
        self.entries.retain_mut(|entry| {
            let gone = matches!(
                fs::metadata(&entry.transcript),
                Err(error) if error.kind() == ErrorKind::NotFound
            );
            if gone {
                return !entry.transcript_seen
                    && now.saturating_sub(entry.recorded_at) <= NO_TRANSCRIPT.as_secs();
            }
            entry.transcript_seen = true;
            true
        });
    }

    /// Recorded session entries in newest-first order.
    #[must_use]
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
}

/// Every pane index under `dir`, by block, in no set order; none when
/// `dir` does not exist. A file whose name is no block ID is skipped.
///
/// # Errors
///
/// Fails when `dir` cannot be listed or an index file cannot be read.
pub fn panes(dir: &Path) -> Result<Vec<(BlockId, PaneIndex)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("list {}", dir.display())),
    };
    let mut panes = Vec::new();
    for entry in entries {
        let name = entry?.file_name();
        let Some(block) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|stem| BlockId::try_new(stem).ok())
        else {
            continue;
        };
        let pane = PaneIndex::load(dir, &block)?;
        panes.push((block, pane));
    }
    Ok(panes)
}

/// Seconds since the Unix epoch.
#[must_use]
pub fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs())
}

/// `$XDG_STATE_HOME/rawr`, or `~/.local/state/rawr`.
///
/// # Errors
///
/// Fails when `XDG_STATE_HOME` is unset and no home directory is found.
pub fn state_dir() -> Result<PathBuf> {
    let base = match env::var_os("XDG_STATE_HOME") {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => env::home_dir()
            .context("no home directory")?
            .join(".local/state"),
    };
    Ok(base.join("rawr"))
}

/// Deletes the index files under `dir` for blocks absent from `live`.
///
/// Files modified at or after `listed` are kept so concurrent `record` writes
/// that raced with the block listing survive.
///
/// # Errors
///
/// Fails when `dir` cannot be read or a stale index file cannot be removed.
pub fn prune_except<S: BuildHasher>(
    dir: &Path,
    live: &HashSet<BlockId, S>,
    listed: SystemTime,
) -> Result<()> {
    let keep: HashSet<String> = live.iter().map(BlockId::file_name).collect();
    for entry in fs::read_dir(dir).with_context(|| format!("list {}", dir.display()))? {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        let is_index = name
            .strip_suffix(".json")
            .is_some_and(|stem| BlockId::try_new(&format!("block:{stem}")).is_ok());
        let written_since = entry
            .metadata()
            .and_then(|meta| meta.modified())
            .is_ok_and(|modified| modified >= listed);
        if is_index && !keep.contains(name) && !written_since {
            fs::remove_file(entry.path())
                .with_context(|| format!("remove {}", entry.path().display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
