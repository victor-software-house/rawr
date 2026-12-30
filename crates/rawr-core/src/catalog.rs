//! Every resumable local Claude Code session, for search.
//!
//! Claude Code appends one line per typed prompt to `history.jsonl`, naming
//! the session and the folder it started in. That one file is the search
//! index: it holds the words a user remembers a session by. One listing of
//! `projects/*/` says which sessions still have a transcript, and each found
//! session's title comes from its transcript's end, read once per load.

use std::{
    borrow::Cow,
    cmp::Reverse,
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    hash::BuildHasher,
    io::{BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

use anyhow::{Context, Result};
use memchr::{memchr, memmem};
use serde::{Deserialize, Serialize};

use crate::session::{Agent, UNTITLED, sanitize, transcript_title};

/// The longest title drawn from a first prompt, in characters.
const TITLE_CHARS: usize = 120;

/// A session search can find.
#[derive(Debug, Clone)]
pub struct Found {
    /// Session metadata and title.
    pub agent: Agent,
    /// Its prompts, folder, ID and title, lowercase, one per line.
    text: String,
    /// When its latest prompt was typed, in milliseconds since the epoch.
    latest: u64,
    /// Whether the title came from a typed prompt rather than a slash command.
    titled: bool,
    /// Its prompts as typed, oldest first, for the line a search shows.
    prompts: Vec<String>,
    /// Its transcript, which a deep search reads.
    pub transcript: PathBuf,
}

/// A session's transcript, as one listing of `projects/*/` finds it.
#[derive(Debug)]
pub struct Transcript {
    /// Path to the JSONL transcript file.
    pub path: PathBuf,
    /// When it was last written.
    pub modified: Option<SystemTime>,
}

/// One line of `history.jsonl`.
#[derive(Debug, Deserialize)]
struct Prompt<'line> {
    #[serde(borrow)]
    display: Cow<'line, str>,
    #[serde(borrow)]
    project: Cow<'line, str>,
    #[serde(rename = "sessionId", borrow)]
    session_id: Option<Cow<'line, str>>,
    timestamp: u64,
}

/// The words of `query`, lowercase; a session matches when it holds them all.
#[must_use]
pub fn terms(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

fn holds_all(text: &str, terms: &[String]) -> bool {
    terms.iter().all(|term| text.contains(term.as_str()))
}

/// The sessions under `claude` that still have a transcript and that no
/// process in `live` has open, newest prompt first.
///
/// # Errors
///
/// Fails when `history.jsonl` or the projects folder exists but cannot be
/// read. A missing one means no sessions.
pub fn load<S: BuildHasher>(claude: &Path, live: &HashSet<String, S>) -> Result<Vec<Found>> {
    let transcripts = transcripts(&claude.join("projects"))?;
    let path = claude.join("history.jsonl");
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("open {}", path.display())),
    };
    let now = SystemTime::now();
    let mut sessions: BTreeMap<String, Found> = BTreeMap::new();
    for row in BufReader::new(file).split(b'\n') {
        let row = row.with_context(|| format!("read {}", path.display()))?;
        let Ok(prompt) = serde_json::from_slice::<Prompt<'_>>(&row) else {
            continue;
        };
        let Some(id) = prompt.session_id.as_deref() else {
            continue;
        };
        if live.contains(id) {
            continue;
        }
        let Some(transcript) = transcripts.get(id) else {
            continue;
        };
        let found = sessions.entry(id.to_owned()).or_insert_with(|| Found {
            agent: Agent {
                session_id: id.to_owned(),
                cwd: prompt.project.as_ref().to_owned(),
                title: title(&prompt.display),
                idle: transcript
                    .modified
                    .and_then(|at| now.duration_since(at).ok()),
                transcript: transcript.path.clone(),
            },
            text: [
                prompt.project.to_lowercase(),
                id.to_lowercase(),
                String::new(),
            ]
            .join("\n"),
            latest: 0,
            titled: false,
            prompts: Vec::new(),
            transcript: transcript.path.clone(),
        });
        if !found.titled && !is_command(&prompt.display) {
            found.agent.title = title(&prompt.display);
            found.titled = true;
        }
        found.prompts.push(prompt.display.as_ref().to_owned());
        found.text.push_str(&prompt.display.to_lowercase());
        found.text.push('\n');
        found.latest = found.latest.max(prompt.timestamp);
    }
    for found in sessions.values_mut() {
        if let Some(title) = transcripts
            .get(&found.agent.session_id)
            .and_then(|transcript| transcript_title(&transcript.path))
        {
            found.agent.title = sanitize(&title);
            found.text.push_str(&title.to_lowercase());
            found.text.push('\n');
        }
    }
    let mut found: Vec<Found> = sessions.into_values().collect();
    found.sort_by_key(|found| Reverse(found.latest));
    Ok(found)
}

/// Every `projects/*/<session id>.jsonl`, by session ID.
///
/// # Errors
///
/// Fails when `projects` exists and cannot be listed.
pub fn transcripts(projects: &Path) -> Result<HashMap<String, Transcript>> {
    let mut found = HashMap::new();
    let folders = match fs::read_dir(projects) {
        Ok(folders) => folders,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(found),
        Err(error) => return Err(error).with_context(|| format!("list {}", projects.display())),
    };
    for folder in folders.flatten() {
        let Ok(files) = fs::read_dir(folder.path()) else {
            continue;
        };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_none_or(|ext| ext != "jsonl") {
                continue;
            }
            let Some(id) = path.file_stem().and_then(|stem| stem.to_str()) else {
                continue;
            };
            let id = id.to_owned();
            let modified = file.metadata().and_then(|meta| meta.modified()).ok();
            found.insert(id, Transcript { path, modified });
        }
    }
    Ok(found)
}

/// Whether a prompt is a slash command, such as `/config`, which says
/// nothing about what the session was for.
fn is_command(prompt: &str) -> bool {
    prompt.trim_start().starts_with('/')
}

/// The first non-blank line of a prompt, safe to draw, cut at
/// [`TITLE_CHARS`] with `…`.
fn title(prompt: &str) -> String {
    let line = prompt
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map_or_default(sanitize);
    if line.is_empty() {
        UNTITLED.to_owned()
    } else if line.chars().count() <= TITLE_CHARS {
        line
    } else {
        let cut: String = line.chars().take(TITLE_CHARS).collect();
        format!("{}…", cut.trim_end())
    }
}

/// The sessions matching `terms`: the pane's own first, in the pane's order,
/// then every other match from `catalog`, newest first, each session once.
#[must_use]
pub fn search(pane: &[Agent], catalog: &[Found], terms: &[String]) -> Vec<Agent> {
    let by_id: HashMap<&str, &Found> = catalog
        .iter()
        .map(|found| (found.agent.session_id.as_str(), found))
        .collect();
    let mut shown: HashSet<&str> = HashSet::new();
    let mut results = Vec::new();
    for agent in pane {
        let mut text = [
            agent.title.to_lowercase(),
            agent.cwd.to_lowercase(),
            agent.session_id.to_lowercase(),
            String::new(),
        ]
        .join("\n");
        if let Some(found) = by_id.get(agent.session_id.as_str()) {
            text.push_str(&found.text);
        }
        if holds_all(&text, terms) && shown.insert(agent.session_id.as_str()) {
            results.push(agent.clone());
        }
    }
    for found in catalog {
        if holds_all(&found.text, terms) && shown.insert(found.agent.session_id.as_str()) {
            results.push(found.agent.clone());
        }
    }
    results
}

/// A session a search found, with the line that matched.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Hit {
    /// Matched session metadata.
    pub agent: Agent,
    /// The typed prompt, or the stretch of transcript, that holds the first
    /// search word, cut around it.
    pub snippet: Option<String>,
    /// How many prompts the user typed in the session.
    pub prompts: usize,
}

/// The longest snippet, in characters.
const SNIPPET_CHARS: usize = 160;

/// `text` cut to about `SNIPPET_CHARS` around the first place `term`
/// occurs, on one line and safe to draw. `term` is lowercased with
/// [`str::to_lowercase`], as [`terms`] does, since the text is lowercased the
/// same way to find it.
#[must_use]
pub fn around(text: &str, term: &str) -> String {
    let flat = sanitize(&text.split_whitespace().collect::<Vec<_>>().join(" "));
    // Lowercasing can lengthen a character, so `starts` maps each byte of
    // `lower` back to the character of `flat` it came from.
    let mut lower = String::new();
    let mut starts = Vec::new();
    for c in flat.chars() {
        starts.push(lower.len());
        lower.extend(c.to_lowercase());
    }
    let chars: Vec<char> = flat.chars().collect();
    let at = lower.find(term).map_or(0, |byte| {
        starts
            .partition_point(|&start| start <= byte)
            .saturating_sub(1)
    });
    let start = at.saturating_sub(SNIPPET_CHARS / 3);
    let end = (start + SNIPPET_CHARS).min(chars.len());
    let mut cut: String = chars.get(start..end).unwrap_or_default().iter().collect();
    if start > 0 {
        cut.insert(0, '…');
    }
    if end < chars.len() {
        cut.push('…');
    }
    cut
}

/// Like [`search`], with the line that matched and the session's prompt
/// count.
#[must_use]
pub fn hits(pane: &[Agent], catalog: &[Found], terms: &[String]) -> Vec<Hit> {
    let by_id: HashMap<&str, &Found> = catalog
        .iter()
        .map(|found| (found.agent.session_id.as_str(), found))
        .collect();
    let first = terms.first().map_or_default(String::as_str);
    search(pane, catalog, terms)
        .into_iter()
        .map(|agent| {
            let found = by_id.get(agent.session_id.as_str());
            let snippet = found.and_then(|found| {
                found
                    .prompts
                    .iter()
                    .rev()
                    .find(|prompt| prompt.to_lowercase().contains(first))
                    .map(|prompt| around(prompt, first))
            });
            Hit {
                prompts: found.map_or(0, |found| found.prompts.len()),
                agent,
                snippet,
            }
        })
        .collect()
}

/// The sessions in `catalog` whose transcript holds every term, though no
/// prompt or title does: what Claude wrote, tool output, file names. Each
/// transcript is read line by line through one buffer, and only until every
/// term has turned up; `skip` holds the sessions already found.
pub fn deep<S: BuildHasher>(
    catalog: &[Found],
    terms: &[String],
    skip: &HashSet<String, S>,
    stale: impl Fn() -> bool,
) -> Vec<Hit> {
    let Some(first) = terms.first() else {
        return Vec::new();
    };
    catalog
        .iter()
        .filter(|found| !skip.contains(&found.agent.session_id))
        .take_while(|_| !stale())
        .filter_map(|found| {
            let raw = scan(&found.transcript, terms, &stale)?;
            Some(Hit {
                agent: found.agent.clone(),
                snippet: Some(around(&raw, first)),
                prompts: found.prompts.len(),
            })
        })
        .collect()
}

/// How much of a transcript one step of a search reads.
const PART: u64 = 1 << 18;

/// Reads the transcript at `path` from its newest line back, a part at a
/// time, and returns the stretch around the first term's newest spoken
/// occurrence, once every term has occurred in a spoken line; `None` when
/// one never does, or when `stale` says a newer search has begun, which
/// it asks between parts. Memory stays at a part, or the longest line.
fn scan(path: &Path, terms: &[String], stale: &impl Fn() -> bool) -> Option<String> {
    let first = terms.first()?;
    let mut file = File::open(path).ok()?;
    let mut back = file.metadata().ok()?.len();
    let mut size = PART;
    let mut lower = Vec::new();
    let mut seen = vec![false; terms.len()];
    let mut snippet = None;
    while back > 0 {
        if stale() {
            return None;
        }
        let from = back.saturating_sub(size);
        file.seek(SeekFrom::Start(from)).ok()?;
        let mut bytes = vec![0; usize::try_from(back - from).ok()?];
        file.read_exact(&mut bytes).ok()?;
        // The part's first bytes end a line that starts before it; a line
        // longer than the part takes a larger one.
        let start = if from == 0 {
            0
        } else {
            match memchr(b'\n', &bytes) {
                Some(at) if at + 1 < bytes.len() => at + 1,
                _ => {
                    size = size.saturating_mul(2);
                    continue;
                }
            }
        };
        for line in bytes
            .get(start..)
            .unwrap_or_default()
            .rsplit(|byte| *byte == b'\n')
        {
            // Only what the user and Claude wrote counts: the instructions,
            // reminders and attachments Claude Code adds to every session
            // would match everything.
            if !spoken(line) {
                continue;
            }
            lower.clear();
            lower.extend(line.iter().map(u8::to_ascii_lowercase));
            for (term, seen) in terms.iter().zip(seen.iter_mut()) {
                if *seen {
                    continue;
                }
                let Some(at) = memmem::find(&lower, term.as_bytes()) else {
                    continue;
                };
                *seen = true;
                if term == first && snippet.is_none() {
                    let start = at.saturating_sub(SNIPPET_CHARS);
                    let end = (at + SNIPPET_CHARS * 2).min(line.len());
                    snippet = Some(
                        String::from_utf8_lossy(line.get(start..end).unwrap_or_default())
                            .replace("\\n", " ")
                            .replace("\\\"", r#"""#)
                            .replace("\\t", " "),
                    );
                }
            }
            if seen.iter().all(|seen| *seen) {
                return snippet;
            }
        }
        back = from + u64::try_from(start).ok()?;
        size = PART;
    }
    None
}

/// Whether a transcript line holds words the user or Claude wrote: a user
/// or assistant message, and not one Claude Code marks as its own, such as
/// the loaded instructions or a reminder. Claude Code writes these keys in
/// this case, so the raw line is checked.
fn spoken(line: &[u8]) -> bool {
    let has = |needle: &[u8]| memmem::find(line, needle).is_some();
    (has(br#""type":"user""#) || has(br#""type":"assistant""#))
        && !has(br#""isMeta":true"#)
        && !has(b"<system-reminder>")
        && !has(br#""tool_use_id""#)
}

#[cfg(test)]
mod tests;
