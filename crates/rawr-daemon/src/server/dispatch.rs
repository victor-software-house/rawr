//! Daemon handshake handling and `ToDaemon` request dispatch.

use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Error, Result, anyhow};
use rawr_core::{
    config::Config,
    facts::Way,
    index::BlockId,
    protocol::{FromDaemon, Here, PROTOCOL, Reach, Role, ToDaemon, Visibility},
    session::{Agent, SessionId},
};

use super::{
    conn::Phase,
    mux::Mux,
    state::{Client, FactsJob, Handoff, PageJob, SearchJob, expire, hold, notice},
    workers::Job,
};
use crate::{
    actions,
    resume::{self, Asked, Focus, Resumed},
    suspend::{self, BusyPolicy, DraftPolicy, DraftRefused, Mode, Options, Target},
};

/// How long a go-to waits for the copy it started to take over before the
/// daemon gives up on the hand-off.
const HANDOFF_WAIT: Duration = Duration::from_secs(10);

impl Mux {
    pub(super) fn handle_line(&mut self, index: usize, line: &[u8]) {
        let Ok(request) = serde_json::from_slice::<ToDaemon>(line) else {
            if let Some(conn) = self.conns.get_mut(index) {
                conn.closed = true;
            }
            return;
        };
        match self.conns.get(index).map(|conn| &conn.phase) {
            None => {}
            Some(Phase::Handshake { accepted_at: _ }) => self.handle_handshake(index, request),
            Some(Phase::Refused {
                peer_newer,
                refused_at: _,
            }) => {
                let should_shut_down = *peer_newer && matches!(request, ToDaemon::Shutdown);
                if let Some(conn) = self.conns.get_mut(index) {
                    conn.closed = true;
                }
                if should_shut_down {
                    self.shut_down();
                }
            }
            Some(Phase::Admitted {
                id,
                view,
                here,
                role: _,
                asked,
                generation,
            }) => {
                let id = *id;
                let view = *view;
                let here = here.clone();
                let asked = Arc::clone(asked);
                let generation = Arc::clone(generation);
                self.handle_request(id, view, here, &asked, &generation, request);
            }
        }
    }

    fn handle_handshake(&mut self, index: usize, request: ToDaemon) {
        let ToDaemon::Hello {
            protocol,
            view,
            here,
            role,
        } = request
        else {
            if let Some(conn) = self.conns.get_mut(index) {
                conn.closed = true;
            }
            return;
        };
        if protocol == PROTOCOL {
            self.admit_client(index, view, here, role);
        } else if let Some(conn) = self.conns.get_mut(index) {
            conn.queue_message(&FromDaemon::Refused { protocol: PROTOCOL });
            conn.phase = Phase::Refused {
                peer_newer: protocol > PROTOCOL,
                refused_at: Instant::now(),
            };
        }
    }

    fn admit_client(&mut self, index: usize, view: Option<u64>, here: Option<Here>, role: Role) {
        let (id, view) = {
            let mut state = hold(&self.hub.state);
            let (id, view) = state.admit(view);
            let carry = state
                .handoffs
                .get(&view)
                .map(|handoff| handoff.carry.clone());
            let focused = here
                .as_ref()
                .and_then(|location| state.focused_for(&location.block));
            let (reach, reason) = state.link.clone();
            let mut client = Client::new(role.clone(), here.clone());
            client.push(FromDaemon::Welcome {
                view,
                carry,
                focused,
            });
            if reach == Reach::Live {
                match &role {
                    Role::Full => {
                        client.push(FromDaemon::Panes {
                            panes: state.panes.clone(),
                        });
                    }
                    Role::StandIn { block } => {
                        let own = state.panes.iter().find(|pane| pane.block_id == *block);
                        client.last_pane = own.cloned();
                        client.push(FromDaemon::Panes {
                            panes: own.cloned().into_iter().collect(),
                        });
                    }
                }
            }
            client.push(FromDaemon::Link {
                state: reach,
                reason,
            });
            state.clients.insert(id, client);
            drop(state);
            (id, view)
        };
        if matches!(role, Role::Full) {
            self.hub.closed_gate.enter_full();
        }
        if let Some(conn) = self.conns.get_mut(index) {
            conn.phase = Phase::Admitted {
                id,
                view,
                here,
                role,
                asked: Arc::new(AtomicU64::new(0)),
                generation: Arc::new(AtomicU64::new(0)),
            };
        }
    }

    #[expect(
        clippy::too_many_lines,
        reason = "dispatch table with one arm per ToDaemon request variant"
    )]
    fn handle_request(
        &mut self,
        id: u64,
        view: u64,
        here: Option<Here>,
        asked: &Arc<AtomicU64>,
        generation: &Arc<AtomicU64>,
        request: ToDaemon,
    ) {
        match request {
            ToDaemon::Hello {
                protocol: _,
                view: _,
                here: _,
                role: _,
            } => {}
            ToDaemon::Visibility { visibility } => {
                let mut state = hold(&self.hub.state);
                state.set_visibility(id, visibility);
                self.hub.evict_if_idle(&state);
                drop(state);
                if visibility == Visibility::Active {
                    self.hub.wake();
                }
            }
            ToDaemon::Facts { path } => {
                let request_id = asked.fetch_add(1, Ordering::AcqRel) + 1;
                let _ = self.hub.workers.facts.send(FactsJob {
                    client_id: id,
                    request_id,
                    latest: Arc::clone(asked),
                    path,
                });
            }
            ToDaemon::Older {
                path,
                list,
                before,
                count,
            } => {
                let _ = self.hub.workers.pages.send(PageJob {
                    client_id: id,
                    job: Job::page(path, Way::Older, list, before, count),
                });
            }
            ToDaemon::Newer {
                path,
                list,
                after,
                count,
            } => {
                let _ = self.hub.workers.pages.send(PageJob {
                    client_id: id,
                    job: Job::page(path, Way::Newer, list, after, count),
                });
            }
            ToDaemon::Around {
                path,
                list,
                at,
                count,
                ask,
            } => {
                let _ = self.hub.workers.pages.send(PageJob {
                    client_id: id,
                    job: Job::around(path, list, at, count, ask),
                });
            }
            ToDaemon::Search {
                id: search_id,
                query,
                pane,
            } => {
                generation.store(search_id, Ordering::Release);
                let _ = self.hub.workers.searches.send(SearchJob::new(
                    id,
                    search_id,
                    Arc::clone(generation),
                    query,
                    pane,
                ));
            }
            ToDaemon::Drawn => {
                let handoff = hold(&self.hub.state).handoffs.remove(&view);
                if let (Some(handoff), Some(new)) = (handoff, here) {
                    let hub = Arc::clone(&self.hub);
                    thread::spawn(move || {
                        if let Err(error) = actions::take_over(&new, &handoff.target, &handoff.old)
                        {
                            notice(&hub, id, &error);
                        }
                        hold(&hub.state).going.remove(&handoff.from);
                    });
                }
            }
            ToDaemon::GoTo {
                session,
                block,
                carry,
            } => {
                let ticket = {
                    let mut state = hold(&self.hub.state);
                    if !state.going.insert(id) {
                        return;
                    }
                    let ticket = state.next;
                    state.next = state.next.saturating_add(1);
                    if let Some(old) = here.clone() {
                        state.handoffs.insert(
                            view,
                            Handoff {
                                carry: actions::handed(carry, &block),
                                old,
                                target: block.clone(),
                                from: id,
                                ticket,
                            },
                        );
                    }
                    ticket
                };
                let hub = Arc::clone(&self.hub);
                thread::spawn(move || {
                    let went = actions::go_to(here.as_ref(), &session, &block, view);
                    let handed = matches!(went, Ok(actions::Went::Handed));
                    if !handed {
                        let mut state = hold(&hub.state);
                        state.handoffs.remove(&view);
                        state.going.remove(&id);
                    }
                    if let Err(error) = went {
                        notice(&hub, id, &error);
                    }
                    if handed {
                        thread::sleep(HANDOFF_WAIT);
                        let expired = expire(&mut hold(&hub.state), view, ticket, id);
                        if expired {
                            notice(&hub, id, &anyhow!("the new window did not open"));
                        }
                    }
                });
            }
            ToDaemon::Resume { agent } => {
                let hub = Arc::clone(&self.hub);
                thread::spawn(move || {
                    let floating = here
                        .as_ref()
                        .filter(|here| actions::floats(here).unwrap_or(false));
                    if let Some(answer) = resume_answer(floating, agent, resume::run) {
                        let _ = hub.send_to(id, answer);
                    }
                });
            }
            ToDaemon::ExecIn {
                block,
                agent,
                marker,
            } => {
                let mut state = hold(&self.hub.state);
                let took = state.exec_in(&block, agent, marker);
                state.enqueue(id, FromDaemon::Execed { sent: took });
                drop(state);
                self.hub.wake();
            }
            ToDaemon::Suspend { block, force } => {
                let hub = Arc::clone(&self.hub);
                thread::spawn(move || {
                    let grace = Config::load()
                        .map_or_else(|_| Duration::from_secs(5), |config| config.suspend.grace);
                    let draft = if force { DraftPolicy::Force } else { DraftPolicy::Skip };
                    let outcome = BlockId::try_new(&block).and_then(|block_id| {
                        suspend::one(
                            &Target::Block(block_id),
                            Options {
                                busy: BusyPolicy::Refuse,
                                draft,
                                mode: Mode::Apply,
                                grace,
                            },
                        )
                    });
                    if let Err(error) = outcome {
                        if let Some(refused) = error.downcast_ref::<DraftRefused>() {
                            let _ = hub.send_to(
                                id,
                                FromDaemon::SuspendDraft {
                                    block: refused.block.clone(),
                                    reason: refused.reason.clone(),
                                },
                            );
                        } else {
                            notice(&hub, id, &error);
                        }
                    }
                });
            }
            ToDaemon::Shutdown => self.shut_down(),
        }
    }

    fn shut_down(&mut self) {
        let _ = fs::remove_file(&self.socket_path);
        self.shutdown = true;
    }
}

/// What a window hears after it asked to resume `agent`. A floating window
/// has no pane of its own to take the session, so `run` resumes it in the
/// pane that recorded it, else a new tab in the window's own Rex session,
/// which `floating` names, shown there, and the window hears only of a failure.
/// A tiled window becomes the agent itself.
pub(super) fn resume_answer(
    floating: Option<&Here>,
    agent: Agent,
    run: impl FnOnce(&SessionId, &Asked, Focus, Option<&str>) -> Result<Resumed>,
) -> Option<FromDaemon> {
    let Some(window) = floating else {
        return Some(FromDaemon::Exec {
            agent,
            marker: None,
        });
    };
    agent
        .session_id
        .parse::<SessionId>()
        .map_err(Error::from)
        .and_then(|session| {
            run(
                &session,
                &Asked::Recorded,
                Focus::Show,
                Some(&window.session),
            )
        })
        .err()
        .map(|error| FromDaemon::Notice {
            text: format!("{error:#}"),
        })
}

#[cfg(test)]
mod tests;
