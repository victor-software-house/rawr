//! Transcript titles, working directory sniffing, and title caching.

use std::{
    collections::HashMap,
    fs::{self, File},
    io::{BufRead, BufReader, Read, Seek, SeekFrom},
    mem,
    path::{Path, PathBuf},
    time::SystemTime,
};

use memchr::{memchr, memmem::Finder, memrchr};
use serde::Deserialize;

/// The file state a title was read from. It contains the transcript's
/// modified time and length, and the modified time of the session's
/// `custom-title.json`. [`transcript_title`] reads both files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Seen {
    modified: SystemTime,
    len: u64,
    side: Option<SystemTime>,
}

/// The titles read from transcripts, each stored with the file state it was
/// read from. A title is read again only when its transcript or its title
/// file changed.
///
/// Two generations let a transcript that is not looked up drop out:
/// [`Titles::sweep`] keeps the titles looked up in the last round and drops
/// the rest.
#[derive(Debug, Default)]
pub struct Titles {
    last: HashMap<PathBuf, (Seen, Option<String>)>,
    next: HashMap<PathBuf, (Seen, Option<String>)>,
}

impl Titles {
    /// The title of the transcript at `path`. It is read from the files only
    /// when `modified`, `len` or the title file's modified time differs from
    /// the stored file state.
    pub fn title(&mut self, path: &Path, modified: SystemTime, len: u64) -> Option<String> {
        let seen = Seen {
            modified,
            len,
            side: fs::metadata(title_file_path(path))
                .and_then(|meta| meta.modified())
                .ok(),
        };
        let current = |(was, _): &(Seen, Option<String>)| *was == seen;
        let title = match self
            .next
            .remove(path)
            .filter(current)
            .or_else(|| self.last.remove(path).filter(current))
        {
            Some((_, title)) => title,
            None => transcript_title(path),
        };
        self.next.insert(path.to_path_buf(), (seen, title.clone()));
        title
    }

    /// Ends a round: it keeps the titles looked up since the last sweep and
    /// drops the others.
    pub fn sweep(&mut self) {
        self.last = mem::take(&mut self.next);
    }
}

#[derive(Debug, Deserialize)]
struct TitleRow {
    #[serde(rename = "customTitle")]
    custom: Option<String>,
    #[serde(rename = "aiTitle")]
    ai: Option<String>,
}

/// How much [`transcript_title`] reads from each end of a transcript: Claude
/// Code's own session list reads the same 64 KiB at each end
/// (`LITE_READ_BUF_SIZE`). Its writer appends the session's title rows again
/// once 32 KiB have been written since the last time, and again at exit, so
/// the last 64 KiB hold the current titles even after a long line. A title
/// row anywhere else in the middle is not read.
const TITLE_WINDOW: u64 = 64 << 10;

/// Which title row [`last_row`] looks for.
#[derive(Debug, Clone, Copy)]
enum Title {
    /// A title the user set: `{"type":"custom-title","customTitle":...}`.
    User,
    /// A title Claude Code generated: `{"type":"ai-title","aiTitle":...}`.
    Generated,
}

impl Title {
    const fn marker(self) -> &'static [u8] {
        match self {
            Self::User => br#""type":"custom-title""#,
            Self::Generated => br#""type":"ai-title""#,
        }
    }
}

/// The `custom-title.json` file Claude Code keeps beside a session's
/// transcript, at `<project dir>/<session id>/custom-title.json`.
#[derive(Debug, Deserialize)]
struct TitleFile {
    #[serde(rename = "customTitle")]
    custom: String,
}

/// The folder a transcript's session ran in, from the first of its first
/// lines that names one.
#[must_use]
pub fn transcript_cwd(path: &Path) -> Option<String> {
    #[derive(Deserialize)]
    struct Row {
        cwd: Option<String>,
    }
    let file = File::open(path).ok()?;
    BufRead::lines(BufReader::new(file))
        .take(50)
        .map_while(Result::ok)
        .find_map(|line| serde_json::from_str::<Row>(&line).ok()?.cwd)
}

/// Reads the latest user-assigned or generated title from a transcript file,
/// or its sibling `custom-title.json`, without scanning the entire file.
///
/// The title the user set comes from the transcript's last 64 KiB, else from
/// its `custom-title.json` file, else from the first 64 KiB. Failing that,
/// the generated title comes from the last 64 KiB, else the first. Each
/// window skips the partial line at its cut.
#[must_use]
pub fn transcript_title(path: &Path) -> Option<String> {
    let mut file = File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let tail = read_at(&mut file, len.saturating_sub(TITLE_WINDOW))?;
    if len <= TITLE_WINDOW {
        last_row(&tail, Title::User)
            .or_else(|| title_file(path))
            .or_else(|| last_row(&tail, Title::Generated))
    } else {
        let tail_lines = after_first_break(&tail);
        last_row(tail_lines, Title::User)
            .or_else(|| title_file(path))
            .or_else(|| {
                let head = read_at(&mut file, 0)?;
                let head_lines = before_last_break(&head);
                last_row(head_lines, Title::User)
                    .or_else(|| last_row(tail_lines, Title::Generated))
                    .or_else(|| last_row(head_lines, Title::Generated))
            })
    }
}

/// Up to [`TITLE_WINDOW`] bytes of `file` from `offset`.
fn read_at(file: &mut File, offset: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut bytes = Vec::new();
    file.by_ref()
        .take(TITLE_WINDOW)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// `tail` after the partial line it starts in; empty when it holds no other
/// line break than the one ending the file.
fn after_first_break(tail: &[u8]) -> &[u8] {
    let body = tail.strip_suffix(b"\n").unwrap_or(tail);
    memchr(b'\n', body)
        .and_then(|cut| body.get(cut + 1..))
        .unwrap_or_default()
}

/// `head` before the partial line it ends in.
fn before_last_break(head: &[u8]) -> &[u8] {
    memrchr(b'\n', head)
        .and_then(|cut| head.get(..cut))
        .unwrap_or_default()
}

/// The title in the last `kind` row of `lines` that parses, unless blank.
fn last_row(lines: &[u8], kind: Title) -> Option<String> {
    let marker = Finder::new(kind.marker());
    lines
        .rsplit(|&byte| byte == b'\n')
        .filter(|line| marker.find(line).is_some())
        .find_map(|line| {
            let row = serde_json::from_slice::<TitleRow>(line).ok()?;
            match kind {
                Title::User => row.custom,
                Title::Generated => row.ai,
            }
        })
        .filter(|title| !title.trim().is_empty())
}

/// The session's own title file, beside its transcript.
pub(super) fn title_file_path(transcript: &Path) -> PathBuf {
    transcript.with_extension("").join("custom-title.json")
}

/// The title in the session's `custom-title.json`, unless missing or blank.
fn title_file(transcript: &Path) -> Option<String> {
    let bytes = fs::read(title_file_path(transcript)).ok()?;
    let file = serde_json::from_slice::<TitleFile>(&bytes).ok()?;
    Some(file.custom).filter(|title| !title.trim().is_empty())
}

/// `text` safe to draw: control characters dropped, tabs and line breaks
/// turned into spaces. Titles come from transcripts, so an escape sequence in
/// one must not reach the terminal.
#[must_use]
pub fn sanitize(text: &str) -> String {
    text.chars()
        .filter_map(|c| match c {
            '\t' | '\n' | '\r' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect()
}
