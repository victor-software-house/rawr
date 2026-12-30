//! Shared background workers for transcript facts, paging, and catalog search.

use std::{
    collections::HashSet,
    fs, io,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
        mpsc::Receiver,
    },
    thread,
    time::{Duration, Instant, SystemTime},
};

use rawr_core::{
    catalog::{self, Found},
    facts::{self, EntryId, List, Way},
    protocol::FromDaemon,
    session,
};

use super::state::{FactsJob, Hub, PageJob, SearchJob, hold};

/// How often a transcript being read sends what it has found so far.
const SEND_EVERY: Duration = Duration::from_millis(50);

/// Shared worker counts (constant regardless of how many windows connect).
const FACTS_WORKERS: usize = 2;
const SEARCH_WORKERS: usize = 2;

/// One page a window asked for.
pub(super) enum Job {
    /// The entries just before or after an entry.
    Page(PathBuf, Way, List, EntryId, usize),
    /// The entries nearest a place in the transcript.
    Around(PathBuf, List, u64, usize, u64),
}

impl Job {
    pub(super) const fn page(
        path: PathBuf,
        way: Way,
        list: List,
        at: EntryId,
        count: usize,
    ) -> Self {
        Self::Page(path, way, list, at, count)
    }

    pub(super) const fn around(path: PathBuf, list: List, at: u64, count: usize, ask: u64) -> Self {
        Self::Around(path, list, at, count, ask)
    }
}

pub(super) fn spawn_shared_workers(
    hub: &Arc<Hub>,
    facts_rx: Receiver<FactsJob>,
    pages_rx: Receiver<PageJob>,
    searches_rx: Receiver<SearchJob>,
) {
    let facts_rx = Arc::new(Mutex::new(facts_rx));
    for _ in 0..FACTS_WORKERS {
        let hub = Arc::clone(hub);
        let rx = Arc::clone(&facts_rx);
        thread::spawn(move || {
            loop {
                let Ok(job) = hold(&rx).recv() else {
                    break;
                };
                if job.latest.load(Ordering::Acquire) != job.request_id {
                    continue;
                }
                read_facts(&hub, job.client_id, &job.latest, (job.request_id, job.path));
            }
        });
    }
    {
        let hub = Arc::clone(hub);
        thread::spawn(move || {
            for job in pages_rx {
                let answer = answer_page(job.job);
                let _ = hub.send_to(job.client_id, answer);
            }
        });
    }
    let searches_rx = Arc::new(Mutex::new(searches_rx));
    for _ in 0..SEARCH_WORKERS {
        let hub = Arc::clone(hub);
        let rx = Arc::clone(&searches_rx);
        thread::spawn(move || {
            loop {
                let Ok(job) = hold(&rx).recv() else {
                    break;
                };
                if job.latest.load(Ordering::Acquire) != job.id {
                    continue;
                }
                search(
                    &hub,
                    job.client_id,
                    &job.latest,
                    (job.id, job.query, job.pane),
                );
            }
        });
    }
}

pub(super) fn answer_page(job: Job) -> FromDaemon {
    match job {
        Job::Page(path, way, list, at, count) => {
            let (entries, more, failed) = match facts::page(&path, way, list, at, count) {
                Ok(page) => (page.entries, page.more, None),
                Err(error) => (Vec::new(), true, Some(unreadable(&path, &error))),
            };
            FromDaemon::Page {
                path,
                list,
                way,
                at,
                entries,
                more,
                failed,
            }
        }
        Job::Around(path, list, at, count, ask) => {
            let (entries, older, place, failed) = match facts::around(&path, list, at, count) {
                Ok(page) => (page.entries, page.older, page.place, None),
                Err(error) => (Vec::new(), true, None, Some(unreadable(&path, &error))),
            };
            FromDaemon::Around {
                path,
                list,
                ask,
                entries,
                older,
                place,
                failed,
            }
        }
    }
}

/// What a window is told when a page of the transcript at `path` cannot be
/// read.
fn unreadable(path: &Path, error: &io::Error) -> String {
    format!("could not read the transcript {}: {error}", path.display())
}

/// Reads the transcript at `path` from its newest line back, sending the
/// facts after the first part and then every [`SEND_EVERY`], and stops as
/// soon as the window asks for another transcript or disconnects.
fn read_facts(hub: &Hub, client_id: u64, asked: &AtomicU64, (id, path): (u64, PathBuf)) {
    let stale = || asked.load(Ordering::Acquire) != id;
    let mut reading = hold(&hub.facts).take(&path);
    if reading.catch_up(&path).is_none() {
        return;
    }
    // The task list Claude Code keeps wins over the one the calls give.
    let tasks = facts::stored_tasks(&path);
    let mut sent_at: Option<Instant> = None;
    loop {
        let whole = reading.whole();
        let build_facts = || FromDaemon::Facts {
            path: path.clone(),
            facts: {
                let mut facts = reading.facts();
                if let Some(tasks) = &tasks {
                    facts.tasks.clone_from(tasks);
                }
                facts
            },
        };
        if whole {
            let _ = hub.send_to(client_id, build_facts());
        } else if reading.begun() && sent_at.is_none_or(|at| at.elapsed() >= SEND_EVERY) {
            if !hub.offer_facts(client_id, &path, build_facts()) {
                break;
            }
            sent_at = Some(Instant::now());
        }
        if whole || stale() || reading.step_back(&path).is_none() {
            break;
        }
    }
    let keep = hold(&hub.state).has_active_clients();
    if keep {
        hold(&hub.facts).put(path, reading);
    }
}

/// Whether a catalog loaded when `history.jsonl` was last modified at
/// `stored` still serves, with the file last modified at `now`.
pub(super) fn fresh(stored: Option<SystemTime>, now: Option<SystemTime>) -> bool {
    stored == now
}

fn load_catalog(hub: &Hub) -> Option<Arc<[Found]>> {
    let dir = session::claude_dir().ok()?;
    load_catalog_from(hub, &dir)
}

fn load_catalog_from(hub: &Hub, dir: &Path) -> Option<Arc<[Found]>> {
    let modified = fs::metadata(dir.join("history.jsonl"))
        .and_then(|meta| meta.modified())
        .ok();
    let mut held = hold(&hub.catalog);
    let result = match held.as_ref() {
        Some((stored, catalog)) if fresh(*stored, modified) => Some(Arc::clone(catalog)),
        Some(_) | None => {
            let found: Arc<[Found]> = Arc::from(catalog::load(dir, &HashSet::new()).ok()?);
            *held = Some((modified, Arc::clone(&found)));
            Some(found)
        }
    };
    drop(held);
    result
}

fn search(
    hub: &Hub,
    client_id: u64,
    generation: &AtomicU64,
    request: (u64, String, Option<String>),
) {
    let Ok(dir) = session::claude_dir() else {
        return;
    };
    search_in(hub, &dir, client_id, generation, request);
}

fn search_in(
    hub: &Hub,
    dir: &Path,
    client_id: u64,
    generation: &AtomicU64,
    (id, query, pane): (u64, String, Option<String>),
) {
    let stale = || generation.load(Ordering::Acquire) != id;
    let terms = catalog::terms(&query);
    let Some(catalog) = load_catalog_from(hub, dir) else {
        return;
    };
    if terms.is_empty() || stale() {
        let _ = hub.send_to(
            client_id,
            FromDaemon::Hits {
                id,
                hits: Vec::new(),
                read: 0,
                total: 0,
            },
        );
    } else {
        stream_search(
            hub,
            (client_id, id),
            &catalog,
            &terms,
            pane.as_deref(),
            stale,
        );
    }
}

fn stream_search(
    hub: &Hub,
    target: (u64, u64),
    catalog: &[Found],
    terms: &[String],
    pane: Option<&str>,
    stale: impl Fn() -> bool + Copy,
) {
    let (client_id, id) = target;
    let first: Vec<_> = pane
        .and_then(|block| {
            hold(&hub.state)
                .panes
                .iter()
                .find(|known| known.block_id == block)
                .map(|known| {
                    known
                        .sessions
                        .iter()
                        .map(|(agent, _)| agent.clone())
                        .collect()
                })
        })
        .unwrap_or_default();
    let hits = catalog::hits(&first, catalog, terms);
    let skip: HashSet<String> = hits
        .iter()
        .map(|hit| hit.agent.session_id.clone())
        .collect();
    let total = catalog.len();
    if !hub.send_to(
        client_id,
        FromDaemon::Hits {
            id,
            hits,
            read: 0,
            total,
        },
    ) {
        return;
    }
    let mut read = 0;
    for chunk in catalog.chunks(4) {
        if stale() {
            break;
        }
        let hits = catalog::deep(chunk, terms, &skip, stale);
        read += chunk.len();
        if !hub.send_to(
            client_id,
            FromDaemon::Hits {
                id,
                hits,
                read,
                total,
            },
        ) {
            break;
        }
    }
}

#[cfg(test)]
mod tests;
