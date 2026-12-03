//! Event-loop daemon message handling, action dispatch, hibernation, and status
//! reporting helpers.

pub(crate) mod files;

use std::collections::HashMap;
use std::hint;
use std::path::PathBuf;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use anyhow::Result;
use files::open_file;
use ratatui::crossterm::event::Event;
use rawr_core::config::Files;
use rawr_core::protocol::{FromDaemon, Pane, Reach, ToDaemon, Visibility};
use rawr_core::session::Agent;
use rawr_core::status::Status;
use rawr_core::{catalog, memory};
use rawr_daemon::link::{Incoming, Link as DaemonLink};
use rawr_daemon::resume;

use crate::history::{Ask, History, PAGE, PageTail};
use crate::layouts::Layouts;
use crate::markup;
use crate::pacing::{MIN_SLEEP, SPIN_LEAD, Wait};
use crate::state::{self, Action, App, Link};
use crate::terminal::report::{Report, State};

/// How often the spinner turns while a pane works.
pub(crate) const SPIN: Duration = Duration::from_millis(100);

/// How long an untouched stand-in stays active after its initial draw before
/// hibernating its caches and double screen buffers (for panes started in
/// background sessions that never emit `FocusLost`).
pub(crate) const STAND_IN_IDLE: Duration = Duration::from_secs(5);

pub(crate) enum Msg {
    /// A terminal event, with when the input thread read it.
    Input(Event, Instant),
    Daemon(Box<Incoming>),
}

/// Mutable state owned by the event loop alongside `App`.
pub(crate) struct SessionState {
    pub(crate) visibility: Visibility,
    pub(crate) hibernate_after_first_frame: bool,
    pub(crate) stand_in_idle_at: Option<Instant>,
    pub(crate) replacing: bool,
    pub(crate) panes_in: bool,
    pub(crate) generation: u64,
    pub(crate) histories: HashMap<PathBuf, History>,
    pub(crate) asked: Option<PathBuf>,
    pub(crate) shown_path: Option<PathBuf>,
}

/// Outcome of handling one daemon message.
pub(crate) enum DaemonOutcome {
    Continue {
        action: Action,
        calm: bool,
        suppress_draw: bool,
    },
    Exec(Agent),
}

/// Handles one incoming message from the daemon link.
#[expect(
    clippy::too_many_lines,
    reason = "dispatch over every Incoming and FromDaemon variant"
)]
pub(crate) fn handle_daemon(
    incoming: Incoming,
    app: &mut App,
    session: &mut SessionState,
    daemon: &DaemonLink,
) -> DaemonOutcome {
    let mut calm = true;
    let mut suppress_draw = false;
    let action = match incoming {
        Incoming::Connected { carry, focused } => {
            // What this window asked before the link went.
            session.asked = None;
            session.panes_in = false;
            for history in session.histories.values_mut() {
                history.lost();
            }
            app.drop_jump();
            if let Some(carry) = carry {
                session.replacing = true;
                app.restore(carry);
            }
            if session.visibility == Visibility::Idle {
                daemon.send(ToDaemon::Visibility {
                    visibility: Visibility::Idle,
                });
            } else if app.is_stand_in() && focused == Some(false) {
                session.hibernate_after_first_frame = true;
            }
            // Note: Rex's `session.view` reports `focused_block_id`
            // per session, not app-wide visibility, so a stand-in
            // in a hidden background session can still read
            // `focused == Some(true)`. Keep `stand_in_idle_at`
            // armed until `FocusGained` or user interaction proves
            // the pane is actually active on screen.
            if app.focus == state::Focus::Search && !app.query.trim().is_empty() {
                Action::Search
            } else {
                Action::None
            }
        }
        Incoming::Lost(why) => {
            app.link = Link::Stale(why);
            Action::None
        }
        Incoming::Notice(text) => {
            app.notice = Some(text);
            Action::None
        }
        Incoming::Message(message) => {
            match message {
                FromDaemon::Panes { panes } => {
                    let before = app.selected().cloned();
                    let link_before = app.link.clone();
                    session.panes_in = true;
                    app.set_panes(panes);
                    let after = app.selected();
                    if should_refresh_facts(before.as_ref(), after) {
                        session.asked = None;
                    }
                    if app.is_stand_in()
                        && before.as_ref() == after
                        && link_before == app.link
                        && !session.replacing
                    {
                        calm = false;
                        suppress_draw = true;
                    }
                }
                FromDaemon::Link { state, reason } => {
                    let why = reason.unwrap_or_default();
                    app.link = match state {
                        Reach::Live => Link::Live,
                        Reach::Offline => Link::Offline(why),
                        Reach::Stale => Link::Stale(why),
                    };
                }
                FromDaemon::Facts { path, facts: read } => {
                    if session.visibility == Visibility::Active {
                        let stale = session
                            .histories
                            .entry(path.clone())
                            .or_default()
                            .merge(read);
                        app.layouts.forget(&path, &stale);
                    } else {
                        calm = false;
                        suppress_draw = true;
                    }
                }
                FromDaemon::Page {
                    path,
                    list,
                    way,
                    at,
                    entries,
                    more,
                    failed,
                } => {
                    if let Some(history) = session.histories.get_mut(&path) {
                        let ask = Ask {
                            way,
                            list,
                            at,
                            count: PAGE,
                        };
                        if let Some(reason) = failed {
                            history.fail(ask);
                            app.notice = Some(reason);
                        } else {
                            let tail = if more { PageTail::More } else { PageTail::End };
                            let stale = history.land(ask, entries, tail);
                            app.layouts.forget(&path, &stale);
                        }
                    }
                }
                FromDaemon::Around {
                    path,
                    list,
                    ask,
                    entries,
                    older,
                    place,
                    failed,
                } => {
                    let epoch = session
                        .histories
                        .get(&path)
                        .map(|history| history.epoch(list));
                    // An answer the window waits for and cannot
                    // land, as when the numbering changed under
                    // the request by a rewrite of the transcript,
                    // gives up the place.
                    if app.answered(&path, list, ask, epoch) {
                        if let Some(reason) = failed {
                            app.notice = Some(reason);
                            app.drop_jump();
                        } else if let (Some(history), Some(place)) =
                            (session.histories.get_mut(&path), place)
                        {
                            let older_tail = if older { PageTail::More } else { PageTail::End };
                            let (stale, fresh) = history.land_around(list, entries, older_tail);
                            app.layouts.forget(&path, &stale);
                            app.arrive(place, fresh);
                        } else {
                            app.drop_jump();
                        }
                    }
                }
                FromDaemon::Hits {
                    id,
                    hits,
                    read,
                    total,
                } if id == session.generation => {
                    if read == 0 {
                        app.set_results(hits);
                        app.deep = total > 0;
                        app.read = (0, total);
                    } else {
                        app.add_results(hits, (read, total));
                    }
                }
                FromDaemon::Exec { agent, marker } => {
                    // A `rawr resume` waits for this pid to become
                    // the agent; without the marker it would fail.
                    match marker.map(|marker| resume::write_marker(&marker)) {
                        Some(Err(error)) => app.notice = Some(format!("{error:#}")),
                        Some(Ok(())) | None => return DaemonOutcome::Exec(agent),
                    }
                }
                FromDaemon::Notice { text } => app.notice = Some(text),
                FromDaemon::SuspendDraft { block, reason } => {
                    app.note_suspend_draft(block, &reason);
                }
                FromDaemon::Hits {
                    id: _,
                    hits: _,
                    read: _,
                    total: _,
                }
                | FromDaemon::Welcome {
                    view: _,
                    carry: _,
                    focused: _,
                }
                | FromDaemon::Execed { sent: _ }
                | FromDaemon::Refused { protocol: _ } => {}
            }
            Action::None
        }
    };
    DaemonOutcome::Continue {
        action,
        calm,
        suppress_draw,
    }
}

/// Applies one non-quit [`Action`] produced by user input or daemon state.
pub(crate) fn apply_action(
    action: Action,
    app: &mut App,
    session: &mut SessionState,
    files: &Files,
    daemon: &DaemonLink,
) {
    match action {
        Action::None | Action::Wheel(..) | Action::Quit => {}
        Action::OpenFile(index) | Action::FilterFolder(index) => {
            let file = app
                .current()
                .and_then(|agent| session.histories.get(&agent.transcript))
                .and_then(|known| {
                    // Past the changed files come the ones only read.
                    let known = &known.facts;
                    known
                        .files
                        .get(index)
                        .or_else(|| known.read.get(index.checked_sub(known.files.len())?))
                })
                .map(|(path, _)| PathBuf::from(path));
            match (action, file) {
                (Action::OpenFile(_), Some(file)) => open_file(&file, files, app),
                (_, Some(file)) => {
                    let folder = file.parent().map(|folder| folder.display().to_string());
                    app.filters[state::Focus::Session.index()] =
                        folder.map_or_default(|folder| format!("{folder}/"));
                }
                (_, None) => {}
            }
        }
        Action::Resume(agent) => {
            // A floating window resumes in the pane that recorded the
            // session; the daemon decides, and answers `exec` for a
            // tiled one.
            daemon.send(ToDaemon::Resume { agent });
        }
        Action::GoTo {
            session_id,
            block_id,
        } => daemon.send(ToDaemon::GoTo {
            session: session_id,
            block: block_id,
            carry: app.carry(),
        }),
        Action::Suspend { block_id, force } => daemon.send(ToDaemon::Suspend {
            block: block_id,
            force,
        }),
        Action::Search => {
            session.generation += 1;
            if catalog::terms(&app.query).is_empty() {
                app.set_results(Vec::new());
                app.deep = false;
            }
            daemon.send(ToDaemon::Search {
                id: session.generation,
                query: app.query.clone(),
                pane: app.selected().map(|pane| pane.block_id.clone()),
            });
        }
    }
}

/// Drops cached transcript histories, laid-out lines, and rendered markdown,
/// then asks the allocator to release freed pages while the window hibernates.
pub(crate) fn hibernate_caches(
    histories: &mut HashMap<PathBuf, History>,
    layouts: &mut Layouts,
    asked: &mut Option<PathBuf>,
    shown_path: &mut Option<PathBuf>,
) {
    histories.clear();
    histories.shrink_to_fit();
    layouts.clear();
    markup::clear_cache();
    *asked = None;
    *shown_path = None;
    memory::reclaim();
}

/// Whether a `Panes` update should re-request `Facts` for the selected pane.
/// A stopped stand-in whose own pane did not change keeps its cached facts
/// instead of re-fetching on every status change in another pane.
pub(crate) fn should_refresh_facts(before: Option<&Pane>, after: Option<&Pane>) -> bool {
    match (before, after) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some(old), Some(new)) => {
            new.status == Status::Working
                || old.block_id != new.block_id
                || old.status != new.status
                || old.msg != new.msg
                || old.progress != new.progress
                || old.sessions != new.sessions
        }
    }
}

/// Waits for the next message until `wait.at`. A wait that spins sleeps until
/// shortly before then and polls for the rest, unless the sleep would be too
/// short to pay; any other sleeps the whole way.
pub(crate) fn wait_until(receive: &mpsc::Receiver<Msg>, wait: Wait) -> Result<Option<Msg>> {
    let lead = if wait.spin { SPIN_LEAD } else { Duration::ZERO };
    let sleep = wait
        .at
        .saturating_duration_since(Instant::now())
        .saturating_sub(lead);
    if !wait.spin || sleep >= MIN_SLEEP {
        match receive.recv_timeout(sleep) {
            Ok(msg) => return Ok(Some(msg)),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                anyhow::bail!("the app's inputs closed")
            }
        }
    }
    while wait.spin && Instant::now() < wait.at {
        match receive.try_recv() {
            Ok(msg) => return Ok(Some(msg)),
            Err(mpsc::TryRecvError::Empty) => hint::spin_loop(),
            Err(mpsc::TryRecvError::Disconnected) => anyhow::bail!("the app's inputs closed"),
        }
    }
    Ok(None)
}

/// The spinner's frame at `now`: it turns every [`SPIN`], whatever the
/// frames between.
pub(crate) fn spin_at(started: Instant, now: Instant) -> usize {
    usize::try_from(now.saturating_duration_since(started).as_millis() / SPIN.as_millis())
        .unwrap_or(0)
}

/// What a stand-in's status record says: idle, under its session's title,
/// since only the session's origin says rawr.
pub(crate) fn stand_in_status(title: &str) -> Report {
    Report {
        state: State::Idle,
        title: title.to_owned(),
        msg: "r resumes it here".to_owned(),
    }
}

/// What the full app's own status record says now: blocked while any pane
/// needs the user, idle otherwise, so a second waiting pane changes nothing.
pub(crate) fn own_status(app: &App) -> Report {
    let (state, msg) = if app.panes.iter().any(|pane| pane.status.needs_user()) {
        (State::Blocked, "An agent needs you")
    } else {
        (State::Idle, "Every pane and session")
    };
    Report {
        state,
        title: "rawr".to_owned(),
        msg: msg.to_owned(),
    }
}
