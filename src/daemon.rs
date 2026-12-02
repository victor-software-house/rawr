//! `rawr daemon`: one process outside every pane that holds what every
//! `rawr` window shares, the Rex feed, each pane's status, the transcript
//! facts and the search catalog, and serves them over a Unix socket.
//!
//! Each message is one JSON object on one line. The daemon pushes the panes
//! and the link to Rex; a client asks for facts and searches. View state
//! stays in the client.

mod actions;
mod cache;
pub(crate) mod link;
mod server;

use std::path::PathBuf;
use std::time::SystemTime;
use std::{env, fs};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
pub(crate) use server::run as serve;

use crate::app::facts::{EntryId, Facts, List, Said, Way};
use crate::app::feed::Pane;
use crate::app::state::Carry;
use crate::catalog::Hit;
use crate::index;
use crate::session::Agent;

/// What a connected window shows.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Role {
    /// Every pane, its sessions, and search.
    #[default]
    Full,
    /// Only the pane `block` it stands in for.
    StandIn { block: String },
}

/// Whether a connected window is active and drawing or unfocused and
/// hibernating its caches and buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Visibility {
    Active,
    Idle,
}

/// What a client sends.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum ToDaemon {
    /// `protocol` is the [`PROTOCOL`] of the sender, and 0 when the sender
    /// predates it. `build` lets a daemon from before [`PROTOCOL`] parse the
    /// hello. That daemon closes the connection of a hello without it. Drop it
    /// once no such daemon can still run. `view` names the view a hand-off
    /// started this window for; `here` is the Rex pane the window runs in;
    /// `role` distinguishes full windows from single-pane stand-ins.
    Hello {
        build: Build,
        #[serde(default)]
        protocol: u32,
        view: Option<u64>,
        here: Option<Here>,
        #[serde(default)]
        role: Role,
    },
    /// Updates whether this window is actively viewing or hibernating.
    Visibility {
        visibility: Visibility,
    },
    /// The window has drawn the panes, so the window it replaces may go.
    Drawn,
    /// Show a pane in the Rex app; `carry` is the window's view, for a copy
    /// the daemon may start there.
    GoTo {
        session: String,
        block: String,
        carry: Carry,
    },
    /// Resume a session: in its recorded pane or a tab when the window
    /// floats, or in the window itself, which the daemon answers with
    /// `exec`.
    Resume {
        agent: Agent,
    },
    /// Make the window that runs in the pane `block` become `claude --resume`
    /// for `agent`, after it writes its pid to `marker`. The daemon answers
    /// `execed`. The sender is no window: its hello names no pane.
    ExecIn {
        block: String,
        agent: Agent,
        marker: PathBuf,
    },
    /// The facts of one transcript.
    Facts {
        path: PathBuf,
    },
    /// Up to `count` entries of `list` just before the entry `before`, which
    /// the daemon answers with `page`.
    Older {
        path: PathBuf,
        list: List,
        before: EntryId,
        count: usize,
    },
    /// Up to `count` entries of `list` just after the entry `after`, which the
    /// daemon answers with `page`.
    Newer {
        path: PathBuf,
        list: List,
        after: EntryId,
        count: usize,
    },
    /// Up to `count` entries of `list` nearest the byte `at` of the
    /// transcript, which the daemon answers with `around`, naming `ask`.
    Around {
        path: PathBuf,
        list: List,
        at: u64,
        count: usize,
        ask: u64,
    },
    /// Every session that matches `query`, those of the pane `pane` first.
    /// A newer search from the same client ends this one.
    Search {
        id: u64,
        query: String,
        pane: Option<String>,
    },
    Shutdown,
}

/// What the daemon sends.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub(crate) enum FromDaemon {
    /// `view` is the window's view ID; `carry`, when a hand-off started the
    /// window, is the view of the window it replaces; `focused` reports
    /// whether Rex currently focuses the window's pane, when known.
    Welcome {
        view: u64,
        carry: Option<Carry>,
        #[serde(default)]
        focused: Option<bool>,
    },
    /// The window should become `claude --resume` for `agent`, after it
    /// writes its pid to `marker` when there is one: a `rawr resume` waits
    /// for that pid to become the agent.
    Exec {
        agent: Agent,
        marker: Option<PathBuf>,
    },
    /// The answer to `exec_in`: whether a window runs in the pane and was
    /// told to become the agent.
    Execed {
        sent: bool,
    },
    /// One line for the window's status bar, such as why an action failed.
    Notice {
        text: String,
    },
    /// The client's protocol is not `protocol`, the daemon's, and 0 when the
    /// daemon predates it. A client with a newer one should replace the
    /// daemon; one with an older one must leave it running. `build` lets a
    /// `rawr resume` from before [`PROTOCOL`] parse the refusal and open a tab;
    /// without it, that command fails. Drop it once no such command can still
    /// run.
    Refused {
        build: Build,
        #[serde(default)]
        protocol: u32,
    },
    /// Every pane, as it is now.
    Panes {
        panes: Vec<Pane>,
    },
    /// Whether the daemon reaches Rex.
    Link {
        state: Reach,
        reason: Option<String>,
    },
    Facts {
        path: PathBuf,
        facts: Facts,
    },
    /// The answer to `older` or `newer`: the entries, oldest first, and whether
    /// the transcript has more beyond them in the way they were asked for.
    Page {
        path: PathBuf,
        list: List,
        /// The request this answers: the way, and the entry it read from.
        way: Way,
        at: EntryId,
        entries: Vec<Said>,
        more: bool,
        /// Why the transcript could not be read, when it could not. The
        /// entries and `more` then say nothing.
        failed: Option<String>,
    },
    /// The answer to `around` `ask`: the entries, oldest first, whether the
    /// transcript has more before them, and the entry nearest the place asked
    /// for.
    Around {
        path: PathBuf,
        list: List,
        ask: u64,
        entries: Vec<Said>,
        older: bool,
        place: Option<EntryId>,
        /// Why the transcript could not be read, when it could not.
        failed: Option<String>,
    },
    /// A batch of matches for search `id`, after `read` of `total`
    /// transcripts. The first batch, with `read` 0, replaces the results.
    Hits {
        id: u64,
        hits: Vec<Hit>,
        read: usize,
        total: usize,
    },
}

/// A Rex pane, by its session and block IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Here {
    pub(crate) session: String,
    pub(crate) block: String,
}

impl Here {
    /// The pane this process runs in, from Rex's environment.
    pub(crate) fn current() -> Option<Self> {
        Some(Self {
            session: env::var("REX_SESSION").ok()?,
            block: env::var("REX_BLOCK").ok()?,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Reach {
    Live,
    Offline,
    Stale,
}

/// The version of the messages `ToDaemon` and `FromDaemon` carry. The daemon
/// admits a client that sends its own, whatever binary the client runs, so a
/// release that changes no message leaves every running window and the
/// daemon in place.
///
/// Bump it in the same change that alters the shape or the meaning of a
/// message, or stops the daemon doing something a client relies on.
pub(crate) const PROTOCOL: u32 = 2;

/// Which binary a process runs: its path, size and modification time when
/// it started. The hello and the refusal still carry it for a daemon or a
/// command from before [`PROTOCOL`], which read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Build {
    path: PathBuf,
    size: u64,
    modified: Option<SystemTime>,
}

impl Build {
    /// # Errors
    ///
    /// Fails when the running binary cannot be found or read.
    pub(crate) fn current() -> Result<Self> {
        let path = env::current_exe().context("find the rawr binary")?;
        let meta = fs::metadata(&path).context("read the rawr binary")?;
        Ok(Self {
            path,
            size: meta.len(),
            modified: meta.modified().ok(),
        })
    }
}

/// The folder that holds the socket and the locks.
fn folder() -> Result<PathBuf> {
    index::state_dir()
}

fn socket() -> Result<PathBuf> {
    Ok(folder()?.join("daemon.sock"))
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, UNIX_EPOCH};

    use serde_json::Value;

    use super::*;

    const HELLO: &str = include_str!("../testdata/daemon/hello.json");
    const HELLO_BEFORE: &str = include_str!("../testdata/daemon/hello-before-protocol.json");
    const REFUSED: &str = include_str!("../testdata/daemon/refused.json");
    const REFUSED_BEFORE: &str = include_str!("../testdata/daemon/refused-before-protocol.json");

    fn build() -> Build {
        Build {
            path: PathBuf::from("/opt/rawr/1.2.3/bin/rawr"),
            size: 4096,
            // 2025-11-30T00:00:00Z.
            modified: Some(UNIX_EPOCH + Duration::from_hours(490_128)),
        }
    }

    fn json(text: &str) -> Value {
        serde_json::from_str(text).expect("the fixture is JSON")
    }

    /// A change to one of these shapes, or to what a message means, bumps
    /// `PROTOCOL` in the same change; AGENTS.md rule 6 says so. The fixtures
    /// and `protocol` below name version 2, so a bump alone changes neither.
    #[test]
    fn hello_and_refused_keep_the_shape_protocol_2_gave_them() {
        let hello = ToDaemon::Hello {
            build: build(),
            protocol: 2,
            view: Some(7),
            here: Some(Here {
                session: "session:0190a000-0000-7000-8000-00000000000a".to_owned(),
                block: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
            }),
            role: Role::Full,
        };
        assert_eq!(serde_json::to_value(&hello).expect("a hello"), json(HELLO));
        let refused = FromDaemon::Refused {
            build: build(),
            protocol: 2,
        };
        assert_eq!(
            serde_json::to_value(&refused).expect("a refusal"),
            json(REFUSED)
        );
    }

    #[test]
    fn visibility_and_stand_in_role_round_trip() {
        let vis = ToDaemon::Visibility {
            visibility: Visibility::Idle,
        };
        let encoded = serde_json::to_string(&vis).expect("visibility serializes");
        let decoded: ToDaemon = serde_json::from_str(&encoded).expect("visibility parses");
        assert!(matches!(
            decoded,
            ToDaemon::Visibility {
                visibility: Visibility::Idle
            }
        ));
        let welcome = FromDaemon::Welcome {
            view: 3,
            carry: None,
            focused: Some(false),
        };
        let encoded = serde_json::to_string(&welcome).expect("welcome serializes");
        let decoded: FromDaemon = serde_json::from_str(&encoded).expect("welcome parses");
        assert!(matches!(
            decoded,
            FromDaemon::Welcome {
                view: 3,
                carry: None,
                focused: Some(false),
            }
        ));
    }

    #[test]
    fn a_message_from_before_the_protocol_reads_as_protocol_0() {
        let hello: ToDaemon = serde_json::from_str(HELLO_BEFORE).expect("a hello");
        assert!(
            matches!(hello, ToDaemon::Hello { protocol: 0, .. }),
            "{hello:?}"
        );
        let refused: FromDaemon = serde_json::from_str(REFUSED_BEFORE).expect("a refusal");
        assert!(
            matches!(refused, FromDaemon::Refused { protocol: 0, .. }),
            "{refused:?}"
        );
    }
}
