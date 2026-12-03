//! Ratatui terminal interface for
//! [rawr](https://github.com/victor-software-house/rawr): live Rex panes,
//! Claude session transcripts with `nishiki` syntax highlighting, smooth
//! scrolling, and low-footprint stand-in hibernation.
//!
//! All terminal drawing goes to `stderr` so `stdout` stays empty for shell
//! integration. When the user chooses a session, [`run`] restores the terminal
//! and returns the selected [`Agent`] so the caller can replace its process
//! with `claude --resume <id>`.
//!
//! ## Quick start
//!
//! Open the full three-column app or a single-pane stand-in:
//!
//! ```no_run
//! use rawr_app::{Mode, run};
//!
//! // Full app across every Rex pane and local session search.
//! if let Some(agent) = run(None, &Mode::Full)? {
//!     println!("resume {} in {}", agent.session_id, agent.cwd);
//! }
//!
//! // Single-pane stand-in launched by `rawr --startup` in a Rex pane.
//! let stand_in = Mode::StandIn {
//!     block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".to_owned(),
//!     title: "Fix flaky test".to_owned(),
//! };
//! let _chosen = run(None, &stand_in)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! ## Modes and hibernation
//!
//! - [`Mode::Full`] lists every Rex pane, its sessions, and local prompt
//!   search.
//! - [`Mode::StandIn`] shows only the pane's own sessions and hibernates its
//!   double screen buffers, laid-out lines, markdown cache, and transcript
//!   histories after `FocusLost` or five seconds untouched, blocking on input
//!   with zero periodic polling until woken.
//! - Two threads feed one channel (terminal input and daemon updates); wheel
//!   reports pace to a frame clock while keys and clicks draw immediately.
//!
//! ## Modules
//!
//! | Module | Responsibility |
//! |:--|:--|
//! | [`commands`] | Exhaustive mapping from interactive [`state::Action`] values to CLI subcommand names |
//! | [`state`] | Pure terminal-independent application state and [`state::Action`] model |

pub mod commands;
pub(crate) mod history;
mod layouts;
mod markup;
mod pacing;
mod runner;
mod scrollbar;
pub mod state;
mod terminal;
mod theme;
mod view;

use std::collections::HashMap;
use std::sync::mpsc;
use std::time::Instant;
use std::{env, io, thread};

use anyhow::{Context, Result};
use history::PAGE;
use pacing::{Motion, Moves, Pacer, Report as Wheel, Wake};
use ratatui::crossterm::cursor::SetCursorStyle;
use ratatui::crossterm::event::{self, Event, MouseEventKind};
use ratatui::crossterm::execute;
use rawr_core::config::Config;
use rawr_core::facts::Way;
use rawr_core::protocol::{Role, ToDaemon, Visibility};
use rawr_core::session::Agent;
use rawr_daemon::link;
#[cfg(test)]
use runner::files::{Rule, opening, reveal_reason};
#[cfg(test)]
use runner::should_refresh_facts;
use runner::{
    DaemonOutcome, Msg, SPIN, STAND_IN_IDLE, SessionState, apply_action, handle_daemon,
    hibernate_caches, own_status, spin_at, stand_in_status, wait_until,
};
use state::{Action, App, Drag, Focus, Link};
use terminal::report::Reporter;
use terminal::{Pointer, Screen};

/// How a window opens.
#[derive(Debug)]
pub enum Mode {
    /// Every pane, its sessions and the search over every session.
    Full,
    /// A pane's own sessions only, for the pane `block` that a restart
    /// brought back as a fresh shell. `title` names the pane after its
    /// newest resumable session.
    StandIn {
        /// The pane, by Rex block ID.
        block: String,
        /// The pane's terminal title, and the title of its status record.
        title: String,
    },
}

/// Opens the app and returns the session the user chose to resume, or
/// `None` when the user quit. A stand-in lists only its own pane.
///
/// # Errors
///
/// Fails when the terminal cannot be taken, drawn on or read.
#[expect(
    clippy::too_many_lines,
    reason = "one loop that draws, waits and handles every message the window gets"
)]
pub fn run(view: Option<u64>, mode: &Mode) -> Result<Option<Agent>> {
    let files = Config::load()?.files;
    let (send, receive) = mpsc::channel();
    let input = send.clone();
    thread::spawn(move || {
        while let Ok(event) = event::read() {
            if input.send(Msg::Input(event, Instant::now())).is_err() {
                break;
            }
        }
    });
    // The daemon holds the panes, the facts and the search, and acts in Rex;
    // this window holds only its view, and draws.
    let role = match mode {
        Mode::Full => Role::Full,
        Mode::StandIn { block, title: _ } => Role::StandIn {
            block: block.clone(),
        },
    };
    let daemon = link::start(view, role, move |incoming| {
        send.send(Msg::Daemon(Box::new(incoming))).is_ok()
    })?;

    let mut app = match mode {
        Mode::Full => App::new(env::var("REX_BLOCK").ok()),
        Mode::StandIn { block, title: _ } => App::stand_in(block.clone()),
    };
    let is_stand_in = matches!(mode, Mode::StandIn { block: _, title: _ });
    let mut session = SessionState {
        visibility: Visibility::Active,
        // When a stand-in starts in a pane Rex reports unfocused, hibernate
        // right after drawing its first summary frame.
        hibernate_after_first_frame: false,
        // Deadline after which an untouched stand-in hibernates even if Rex
        // never sends `FocusLost` (e.g. a pane inside a background Rex
        // session).
        stand_in_idle_at: is_stand_in.then(|| Instant::now() + STAND_IN_IDLE),
        replacing: false,
        panes_in: false,
        generation: 0,
        histories: HashMap::new(),
        asked: None,
        shown_path: None,
    };
    let title = match mode {
        Mode::Full => None,
        Mode::StandIn { block: _, title } => Some(title.as_str()),
    };
    let mut screen = Screen::enter(title)?;
    execute!(io::stderr(), SetCursorStyle::BlinkingBar).context("set the cursor shape")?;
    let mut reporter = Reporter::default();
    // A stand-in reports once, before its first frame, and never again; the
    // full app reports whenever its own state flips.
    if let Some(title) = title {
        reporter.send(stand_in_status(title))?;
    }
    let started = Instant::now();
    let mut pacer = Pacer::new(started);
    // Where the last frame put what takes a click, which input read before
    // the next frame is matched against.
    let mut hits = view::Hits::default();
    // The spinner's frame in the last frame drawn.
    let mut drawn_spin = usize::MAX;
    // How each scrollbar drew in the last frame, which fades by the clock.
    let mut drawn_bars = app.bar_shades(started);
    // The row each thumb was drawn on, which glides when it moves by itself.
    let mut drawn_rows = app.thumb_rows(started);
    // The lines each list moves in the frame to draw; none once it is drawn.
    let mut due = Some(Moves::default());
    loop {
        if matches!(mode, Mode::Full) {
            reporter.send(own_status(&app))?;
        }
        if session.visibility == Visibility::Active {
            let agent = app.current().cloned();
            if let Some(agent) = &agent
                && session.shown_path.as_ref() != Some(&agent.transcript)
            {
                history::keep_only(&mut session.histories, &agent.transcript);
                session.shown_path = Some(agent.transcript.clone());
                // The place the thumb was going to is in the transcript left
                // behind.
                app.drop_jump();
            }
            if let Some(agent) = &agent
                && session.asked.as_ref() != Some(&agent.transcript)
            {
                session.asked = Some(agent.transcript.clone());
                daemon.send(ToDaemon::Facts {
                    path: agent.transcript.clone(),
                });
            }
            if let Some(moves) = due.take() {
                app.now = Instant::now();
                for (list, lines) in Focus::LISTS.into_iter().zip(moves) {
                    if lines != 0 {
                        app.scroll_lines(list, lines);
                    }
                }
                // The spinner follows its own cadence, so input arriving
                // between its turns never holds it still.
                app.frame = spin_at(started, Instant::now());
                drawn_spin = app.frame;
                app.ahead = app.prefetch.lines(Instant::now());
                let known = agent
                    .as_ref()
                    .and_then(|agent| session.histories.get(&agent.transcript));
                let shown = agent.as_ref().map(|agent| (agent, known));
                screen
                    .draw(|frame| hits = view::draw(frame, &mut app, shown))
                    .context("draw the app")?;
                app.settle(&hits.tops, hits.anchor, &hits.bars);
                app.found_seek(hits.seek);
                drawn_bars = app.bar_shades(app.now);
                drawn_rows = app.thumb_rows(app.now);
                // Entries held past the view toward what is not held, no more
                // than the lead, are asked for before the view reaches them.
                // None while the thumb is held or on its way to a place, which
                // would otherwise ask for every page the view passes.
                if let (Some(agent), Some(reach)) = (&agent, hits.reach)
                    && !app.holds_view()
                    && let Some(history) = session.histories.get_mut(&agent.transcript)
                    && let Some(ask) = history.settle(reach, app.ahead)
                {
                    let path = agent.transcript.clone();
                    daemon.send(match ask.way {
                        Way::Older => ToDaemon::Older {
                            path,
                            list: ask.list,
                            before: ask.at,
                            count: ask.count,
                        },
                        Way::Newer => ToDaemon::Newer {
                            path,
                            list: ask.list,
                            after: ask.at,
                            count: ask.count,
                        },
                    });
                }
                app.cols = hits.width;
                // The window this one replaces stays on screen until this one
                // has drawn the panes; then the daemon swaps them.
                if session.replacing && session.panes_in && matches!(app.link, Link::Live) {
                    session.replacing = false;
                    daemon.send(ToDaemon::Drawn);
                }
                screen.set_pointer(if app.hover.is_some() || app.dragging.is_some() {
                    Pointer::Hand
                } else {
                    Pointer::Default
                })?;
                if session.hibernate_after_first_frame && session.panes_in {
                    session.hibernate_after_first_frame = false;
                    session.stand_in_idle_at = None;
                    session.visibility = Visibility::Idle;
                    screen.set_pointer(Pointer::Default)?;
                    screen.hibernate();
                    hibernate_caches(
                        &mut session.histories,
                        &mut app.layouts,
                        &mut session.asked,
                        &mut session.shown_path,
                    );
                    daemon.send(ToDaemon::Visibility {
                        visibility: Visibility::Idle,
                    });
                }
            }
        }
        // While hibernating, block until input or a daemon message arrives with
        // no periodic animation or fade timers.
        app.now = Instant::now();
        let first = if session.visibility == Visibility::Idle {
            Some(receive.recv().context("the app's inputs closed")?)
        } else {
            // The clock runs while a report waits. Focus on the move wakes the
            // loop every frame of the move. Otherwise the loop sleeps until
            // input, until the spinner turns, or until the pointer leaves long
            // enough to close the side panel.
            let spinner = app.animating().then(|| {
                started
                    + SPIN * u32::try_from(spin_at(started, Instant::now()) + 1).unwrap_or(u32::MAX)
            });
            match pacer.wait(
                if app.moving() {
                    Motion::Moving
                } else {
                    Motion::Still
                },
                &[
                    spinner,
                    app.wake_at(),
                    app.bars_wake(),
                    app.jump_wake(),
                    session.stand_in_idle_at,
                ],
            ) {
                Some(wait) => wait_until(&receive, wait)?,
                None => Some(receive.recv().context("the app's inputs closed")?),
            }
        };
        let woke = Instant::now();
        app.now = woke;
        let was_visible = session.visibility;
        // What reads between frames: the wheel waits for the clock, a key or
        // a click draws at once, and anything else that changes what is on
        // screen draws at once while the clock rests, and on its next tick
        // while it runs.
        let mut reports = Vec::new();
        let mut urgent = false;
        let mut dirty = false;
        for msg in first.into_iter().chain(receive.try_iter()) {
            let mut wheel = false;
            let mut calm = false;
            let mut suppress_draw = false;
            let action = match msg {
                Msg::Input(Event::Key(key), _) => {
                    session.visibility = Visibility::Active;
                    session.hibernate_after_first_frame = false;
                    session.stand_in_idle_at = None;
                    app.on_key(key)
                }
                Msg::Input(Event::Mouse(mouse), at) => {
                    if session.visibility == Visibility::Idle && mouse.kind == MouseEventKind::Moved
                    {
                        suppress_draw = true;
                        Action::None
                    } else {
                        session.visibility = Visibility::Active;
                        session.hibernate_after_first_frame = false;
                        if mouse.kind != MouseEventKind::Moved {
                            session.stand_in_idle_at = None;
                        }
                        let action = app.on_mouse(mouse, hits.under(mouse.column, mouse.row));
                        // A held thumb draws on the clock, as the pointer's
                        // moves do.
                        calm = mouse.kind == MouseEventKind::Moved
                            || (matches!(mouse.kind, MouseEventKind::Drag(_))
                                && matches!(app.dragging, Some(Drag::Thumb(_))));
                        if let Action::Wheel(list, rows) = action {
                            wheel = true;
                            reports.push(Wheel { list, rows, at });
                            Action::None
                        } else {
                            action
                        }
                    }
                }
                Msg::Input(Event::Paste(text), _) => {
                    session.visibility = Visibility::Active;
                    session.hibernate_after_first_frame = false;
                    session.stand_in_idle_at = None;
                    app.on_paste(&text)
                }
                Msg::Input(Event::Resize(..), _) => {
                    if session.visibility == Visibility::Idle {
                        suppress_draw = true;
                    }
                    Action::None
                }
                Msg::Input(Event::FocusGained, _) => {
                    session.visibility = Visibility::Active;
                    session.hibernate_after_first_frame = false;
                    session.stand_in_idle_at = None;
                    Action::None
                }
                Msg::Input(Event::FocusLost, _) => {
                    app.on_blur();
                    session.visibility = Visibility::Idle;
                    session.hibernate_after_first_frame = false;
                    session.stand_in_idle_at = None;
                    suppress_draw = true;
                    Action::None
                }
                Msg::Daemon(incoming) => {
                    match handle_daemon(*incoming, &mut app, &mut session, &daemon) {
                        DaemonOutcome::Exec(agent) => return Ok(Some(agent)),
                        DaemonOutcome::Continue {
                            action,
                            calm: daemon_calm,
                            suppress_draw: daemon_suppress,
                        } => {
                            calm = daemon_calm;
                            suppress_draw = daemon_suppress;
                            action
                        }
                    }
                }
            };
            if !suppress_draw {
                if calm {
                    dirty = true;
                } else {
                    urgent |= !wheel;
                }
            }
            if matches!(action, Action::Quit) {
                return Ok(None);
            }
            apply_action(action, &mut app, &mut session, &files, &daemon);
            // A list whose scroll this message set another way has no use for
            // the wheel reports read before it, and keeps those read after.
            pacer.reset(&app.take_cleared(), &mut reports);
        }
        if session.visibility == Visibility::Active
            && session.stand_in_idle_at.is_some_and(|at| woke >= at)
            && !app.animating()
            && !app.moving()
            && app.dragging.is_none()
        {
            session.visibility = Visibility::Idle;
            session.stand_in_idle_at = None;
        }
        if session.visibility == Visibility::Idle {
            if was_visible == Visibility::Active {
                screen.set_pointer(Pointer::Default)?;
                screen.hibernate();
                hibernate_caches(
                    &mut session.histories,
                    &mut app.layouts,
                    &mut session.asked,
                    &mut session.shown_path,
                );
                daemon.send(ToDaemon::Visibility {
                    visibility: Visibility::Idle,
                });
            }
            due = None;
            continue;
        }
        if was_visible == Visibility::Idle {
            urgent = true;
            daemon.send(ToDaemon::Visibility {
                visibility: Visibility::Active,
            });
        }
        // A thumb let go of, or at rest, on a place no held entry covers asks
        // for the entries there.
        if let Some(jump) = app.take_jump(|list, path| {
            session
                .histories
                .get(path)
                .map_or(0, |history| history.epoch(list))
        }) {
            daemon.send(ToDaemon::Around {
                path: jump.path,
                list: jump.list,
                at: jump.at,
                count: PAGE,
                ask: jump.ask,
            });
        }
        // A pointer past the window's border shuts the drawer once it has
        // stayed away a moment.
        if app.tick() {
            urgent = true;
        }
        due = pacer.wake(&Wake {
            now: woke,
            reports: &reports,
            urgent,
            dirty: dirty
                || (app.animating() && spin_at(started, woke) != drawn_spin)
                || app.bar_shades(woke) != drawn_bars
                || app.thumb_rows(woke) != drawn_rows
                || app.seeking(),
            moving: app.moving(),
        });
    }
}

#[cfg(test)]
mod tests;
