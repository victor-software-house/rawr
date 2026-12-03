//! The feed: one thread that reads Rex and the pane index, and sends the
//! whole list of panes each time something changes.
//!
//! It attaches to every session's events first, then lists each session's
//! blocks and their program status, so no change between the two is lost.
//! An event can only replace a record or remove a pane, so one that the
//! listing already holds changes nothing.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant, SystemTime};

use anyhow::Result;

use crate::app::state;
use crate::catalog;
use crate::index::{self, BlockId, PaneIndex};
use crate::rex::events::Event;
use crate::rex::{Block, Client, Endpoint, Session, StatusRecord, View, session_is_gone};
use crate::session::{self, Agent, Titles};
use crate::status::{self, Status};

/// Maximum time `LiveCache` reuses `live_sessions()` while the sessions
/// directory modification time is unchanged.
const LIVE_TTL: Duration = Duration::from_secs(5);

/// One Rex pane whose index lists a Claude session.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct Pane {
    pub(crate) session_id: String,
    pub(crate) block_id: String,
    /// The session's label and the block's label, as `rawr status` names them.
    pub(crate) name: String,
    pub(crate) status: Status,
    /// The tab that holds the pane, such as `tab 2`.
    pub(crate) tab: String,
    /// How far the deciding record is, 0 to 100, when its program says.
    pub(crate) progress: Option<u8>,
    /// The deciding record's line: what Claude is doing or waits for.
    pub(crate) msg: Option<String>,
    /// The pane's sessions, newest first, each marked when a running Claude
    /// has it open.
    pub(crate) sessions: Vec<(Agent, bool)>,
    /// Whether the pane is gone: a session written lately that no open
    /// pane lists, shown so it can be resumed.
    #[serde(default)]
    pub(crate) closed: bool,
    /// Whether the pane stands for a session chosen from the search that no
    /// pane lists; the app adds it, and it is closed too.
    #[serde(default)]
    pub(crate) opened: bool,
}

impl Pane {
    /// The newest session's title.
    pub(crate) fn title(&self) -> &str {
        self.sessions
            .first()
            .map_or(session::UNTITLED, |(agent, _)| agent.title.as_str())
    }
}

/// What the feed sends.
#[derive(Debug)]
pub(crate) enum Update {
    /// Every pane, as it is now, plus the set of blocks currently focused in
    /// their Rex session's active window.
    Panes {
        panes: Vec<Pane>,
        focused: HashSet<String>,
    },
    /// Rex could not be reached; the text says why.
    Offline(String),
    /// The event stream ended after the panes were listed.
    Stale(String),
}

/// A pane the feed tracks: its records and where its index lives.
struct Tracked {
    session: Session,
    block: Block,
    records: Vec<StatusRecord>,
    /// The tab that holds the block: its label, else its place from 1.
    tab: String,
    /// Whether this block was the active window's focused block when listed.
    focused: bool,
}

/// Caches `session::live_sessions()` by directory modification time and TTL.
#[derive(Default)]
struct LiveCache {
    dir_modified: Option<SystemTime>,
    checked_at: Option<Instant>,
    live: HashSet<String>,
}

impl LiveCache {
    fn current(
        &mut self,
        sessions_dir: Option<&Path>,
        now: Instant,
        load: impl FnOnce() -> HashSet<String>,
    ) -> &HashSet<String> {
        let modified = sessions_dir
            .and_then(|dir| fs::metadata(dir).ok())
            .and_then(|meta| meta.modified().ok());
        let valid = self
            .checked_at
            .is_some_and(|at| now.saturating_duration_since(at) < LIVE_TTL)
            && self.dir_modified == modified;
        if !valid {
            self.live = load();
            self.dir_modified = modified;
            self.checked_at = Some(now);
        }
        &self.live
    }
}

/// Caches parsed `PaneIndex` files by file modification time and byte length.
#[derive(Default)]
struct IndexCache {
    entries: HashMap<String, (Option<(SystemTime, u64)>, PaneIndex)>,
}

impl IndexCache {
    fn load(&mut self, dir: &Path, block: &BlockId) -> Option<PaneIndex> {
        let path = dir.join(block.file_name());
        let stamp = fs::metadata(&path)
            .ok()
            .and_then(|meta| Some((meta.modified().ok()?, meta.len())));
        if let Some((cached_stamp, index)) = self.entries.get(block.as_str())
            && *cached_stamp == stamp
        {
            return Some(index.clone());
        }
        let loaded = PaneIndex::load(dir, block).ok()?;
        self.entries
            .insert(block.as_str().to_owned(), (stamp, loaded.clone()));
        Some(loaded)
    }

    fn retain_blocks(&mut self, live_blocks: &BTreeMap<String, Tracked>) {
        self.entries.retain(|key, _| {
            live_blocks
                .keys()
                .any(|block_id| block_id.strip_prefix("block:").unwrap_or(block_id) == key)
        });
    }
}

/// Runs the feed until the event stream ends or the receiver is gone.
pub(crate) fn run(updates: &Sender<Update>) {
    if let Err(error) = follow(updates) {
        let _ = updates.send(Update::Stale(format!("{error:#}")));
    }
}

fn follow(updates: &Sender<Update>) -> Result<()> {
    let endpoint = match Endpoint::from_environment() {
        Ok(endpoint) => endpoint,
        Err(error) => {
            let _ = updates.send(Update::Offline(format!("{error:#}")));
            return Ok(());
        }
    };
    let (watch, mut lister) = match Client::connect(&endpoint).and_then(|watcher| {
        let lister = Client::connect(&endpoint)?;
        Ok((watcher.watch()?, lister))
    }) {
        Ok(pair) => pair,
        Err(error) => {
            let _ = updates.send(Update::Offline(format!("{error:#}")));
            return Ok(());
        }
    };
    let dir = index::state_dir()?;
    let sessions_dir = session::claude_dir().ok().map(|root| root.join("sessions"));
    let mut panes = BTreeMap::new();
    let mut titles = Titles::default();
    let mut live_cache = LiveCache::default();
    let mut index_cache = IndexCache::default();
    for session in &watch.sessions {
        list_session(&mut lister, session, &mut panes)?;
    }
    if updates
        .send(build_update(
            &panes,
            &dir,
            sessions_dir.as_deref(),
            &mut titles,
            &mut live_cache,
            &mut index_cache,
        ))
        .is_err()
    {
        return Ok(());
    }
    for event in watch.events {
        let changed = match event? {
            Event::ProgramStatusChanged {
                session_id,
                block_id,
                record,
            } => {
                if let Some(pane) = panes.get_mut(&block_id) {
                    replace(&mut pane.records, record);
                } else {
                    relist(&mut lister, &watch.sessions, &session_id, &mut panes)?;
                }
                true
            }
            Event::ProgramStatusRemoved {
                session_id: _,
                block_id,
                ids,
            } => match panes.get_mut(&block_id) {
                Some(pane) => {
                    pane.records.retain(|record| !ids.contains(&record.id));
                    true
                }
                None => false,
            },
            Event::BlockClosed {
                session_id: _,
                block_id,
            } => panes.remove(&block_id).is_some(),
            Event::BlockCreated {
                session_id,
                block_id: _,
            } => {
                relist(&mut lister, &watch.sessions, &session_id, &mut panes)?;
                true
            }
        };
        if changed
            && updates
                .send(build_update(
                    &panes,
                    &dir,
                    sessions_dir.as_deref(),
                    &mut titles,
                    &mut live_cache,
                    &mut index_cache,
                ))
                .is_err()
        {
            return Ok(());
        }
    }
    Ok(())
}

fn build_update(
    panes: &BTreeMap<String, Tracked>,
    dir: &Path,
    sessions_dir: Option<&Path>,
    titles: &mut Titles,
    live_cache: &mut LiveCache,
    index_cache: &mut IndexCache,
) -> Update {
    let focused = panes
        .values()
        .filter(|tracked| tracked.focused)
        .map(|tracked| tracked.block.id.clone())
        .collect();
    let listed = view(panes, dir, sessions_dir, titles, live_cache, index_cache);
    Update::Panes {
        panes: listed,
        focused,
    }
}

/// Puts `record` in place of the record with its ID, or adds it.
fn replace(records: &mut Vec<StatusRecord>, record: StatusRecord) {
    match records.iter_mut().find(|old| old.id == record.id) {
        Some(old) => *old = record,
        None => records.push(record),
    }
}

/// Lists the terminal blocks of `session` and their status records.
fn list_session(
    lister: &mut Client,
    session: &Session,
    panes: &mut BTreeMap<String, Tracked>,
) -> Result<()> {
    let blocks = match lister.blocks(session) {
        Ok(blocks) => blocks,
        Err(error) if session_is_gone(&error) => return Ok(()),
        Err(error) => return Err(error),
    };
    let view = lister.view(&session.id).ok();
    let focused_block = view
        .as_ref()
        .and_then(View::focused_block)
        .map(str::to_owned);
    for block in blocks.into_iter().filter(Block::is_terminal) {
        let Some(records) = lister.program_status(session, &block)? else {
            continue;
        };
        let tab = view
            .as_ref()
            .and_then(|view| view.find(&block.id))
            .map_or_default(|(index, window, _)| match window.label.as_deref() {
                Some(label) if !label.is_empty() && !label.starts_with("Window ") => {
                    label.to_owned()
                }
                _ => format!("tab {index}"),
            });
        let focused = focused_block.as_deref() == Some(block.id.as_str());
        panes.insert(
            block.id.clone(),
            Tracked {
                session: session.clone(),
                block,
                records,
                tab,
                focused,
            },
        );
    }
    Ok(())
}

/// Lists `session_id` again, for a block the feed has not seen.
fn relist(
    lister: &mut Client,
    sessions: &[Session],
    session_id: &str,
    panes: &mut BTreeMap<String, Tracked>,
) -> Result<()> {
    let session = sessions
        .iter()
        .find(|session| session.id == session_id)
        .cloned()
        .unwrap_or_else(|| Session {
            id: session_id.to_owned(),
            label: String::new(),
        });
    list_session(lister, &session, panes)
}

/// The panes whose index lists a session, with each pane's sessions read
/// when its index file changed, so a session recorded since the last update
/// shows. `titles` keeps a title from being read again while its transcript is
/// unchanged.
fn view(
    panes: &BTreeMap<String, Tracked>,
    dir: &Path,
    sessions_dir: Option<&Path>,
    titles: &mut Titles,
    live_cache: &mut LiveCache,
    index_cache: &mut IndexCache,
) -> Vec<Pane> {
    let live = live_cache.current(sessions_dir, Instant::now(), || {
        session::live_sessions().unwrap_or_default()
    });
    index_cache.retain_blocks(panes);
    let listed = panes
        .values()
        .filter_map(|tracked| pane(tracked, dir, live, titles, index_cache))
        .collect();
    titles.sweep();
    listed
}

/// The open panes, then a closed pane for each of `closed` that no open
/// pane lists.
pub(crate) fn with_closed(open: &[Pane], closed: &[Agent]) -> Vec<Pane> {
    let live = session::live_sessions().unwrap_or_default();
    let mut listed = open.to_vec();
    let open_ids: HashSet<String> = listed
        .iter()
        .flat_map(|pane| {
            pane.sessions
                .iter()
                .map(|(agent, _)| agent.session_id.clone())
        })
        .collect();
    listed.extend(
        closed
            .iter()
            .filter(|agent| !open_ids.contains(&agent.session_id))
            .map(|agent| Pane {
                session_id: String::new(),
                block_id: format!("closed:{}", agent.session_id),
                name: agent.short_cwd(),
                status: Status::Stopped,
                tab: "closed".to_owned(),
                progress: None,
                msg: None,
                sessions: vec![(agent.clone(), live.contains(&agent.session_id))],
                closed: true,
                opened: false,
            }),
    );
    listed
}

/// How far back a session with no open pane is still listed.
const CLOSED_WITHIN: Duration = Duration::from_hours(24);

/// How often the transcripts are looked at again for closed sessions.
pub(crate) const CLOSED_EVERY: Duration = Duration::from_secs(15);

/// The most closed sessions listed, newest first.
const CLOSED_MOST: usize = 40;

/// Every session whose transcript was written in the last day, newest
/// first, but the scripted runs that started in a temporary folder.
pub(crate) fn recent() -> Result<Vec<Agent>> {
    let claude = session::claude_dir()?;
    let now = SystemTime::now();
    let mut found: Vec<(Duration, String, PathBuf)> =
        catalog::transcripts(&claude.join("projects"))?
            .into_iter()
            .filter_map(|(id, transcript)| {
                let idle = now.duration_since(transcript.modified?).ok()?;
                (idle < CLOSED_WITHIN).then_some((idle, id, transcript.path))
            })
            .collect();
    found.sort_by_key(|(idle, ..)| *idle);
    Ok(found
        .into_iter()
        .filter_map(|(idle, session_id, transcript)| {
            let cwd = session::transcript_cwd(&transcript)?;
            let title = session::transcript_title(&transcript).map_or_else(
                || session::UNTITLED.to_owned(),
                |title| session::sanitize(&title),
            );
            let agent = Agent {
                session_id,
                cwd,
                title,
                idle: Some(idle),
                transcript,
            };
            (!state::is_scratch(&agent)).then_some(agent)
        })
        .take(CLOSED_MOST)
        .collect())
}

fn pane(
    tracked: &Tracked,
    dir: &Path,
    live: &HashSet<String>,
    titles: &mut Titles,
    index_cache: &mut IndexCache,
) -> Option<Pane> {
    let block = BlockId::try_new(&tracked.block.id).ok()?;
    let mut index = index_cache.load(dir, &block)?;
    index.prune_missing(index::unix_now());
    let sessions: Vec<(Agent, bool)> = session::resumable(index.entries(), &HashSet::new(), titles)
        .into_iter()
        .map(|agent| {
            let running = live.contains(&agent.session_id);
            (agent, running)
        })
        .collect();
    if sessions.is_empty() {
        return None;
    }
    let (progress, msg) = Status::detail(&tracked.records);
    Some(Pane {
        session_id: tracked.session.id.clone(),
        block_id: tracked.block.id.clone(),
        name: pane_name(&tracked.session, &tracked.block),
        status: Status::from_records(&tracked.records),
        tab: tracked.tab.clone(),
        progress,
        msg,
        sessions,
        closed: false,
        opened: false,
    })
}

/// The session's label, then the block's label unless it is the default
/// `shell`, which every terminal pane starts with.
fn pane_name(session: &Session, block: &Block) -> String {
    let session_name = status::name(&session.label, &session.id);
    match block.label.as_str() {
        "" | "shell" => session_name,
        label => format!("{session_name}/{label}"),
    }
}

#[cfg(test)]
mod tests {
    use std::{env, process};

    use super::*;

    #[test]
    fn live_cache_reuses_within_ttl_and_refreshes_past_ttl() {
        let dir = env::temp_dir().join(format!("rawr-feed-live-{}", process::id()));
        fs::create_dir_all(&dir).expect("create temp sessions dir");
        let mut cache = LiveCache::default();
        let t0 = Instant::now();
        let mut calls = 0_usize;
        let first = cache.current(Some(&dir), t0, || {
            calls += 1;
            HashSet::from(["s1".to_owned()])
        });
        assert!(first.contains("s1"));
        assert_eq!(calls, 1);

        let second = cache.current(Some(&dir), t0 + Duration::from_secs(1), || {
            calls += 1;
            HashSet::from(["s2".to_owned()])
        });
        assert!(second.contains("s1"));
        assert_eq!(calls, 1);

        let third = cache.current(Some(&dir), t0 + LIVE_TTL + Duration::from_secs(1), || {
            calls += 1;
            HashSet::from(["s2".to_owned()])
        });
        assert!(third.contains("s2"));
        assert_eq!(calls, 2);
        let _ = fs::remove_dir_all(&dir);
    }
}
