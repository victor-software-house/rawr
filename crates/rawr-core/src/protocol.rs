//! Wire protocol types shared between `rawr-daemon` and `rawr-app`.
//!
//! Each message is one JSON object on one line over the daemon Unix socket.
//! The daemon pushes pane snapshots and Rex connectivity; a client requests
//! transcript facts, pagination pages, searches, and actions.

use std::{env, path::PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::{
    catalog::Hit,
    facts::{EntryId, Facts, List, Said, Way},
    index,
    session::{self, Agent},
    status::Status,
};

/// The version of the messages [`ToDaemon`] and [`FromDaemon`] carry.
///
/// The daemon admits a client that sends its own version, whatever binary the
/// client runs, so a release that changes no message leaves running windows
/// and the daemon in place.
pub const PROTOCOL: u32 = 2;

/// Where keyboard focus stands: one of the three columns, or the search over
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Focus {
    /// Every pane, ordered by what needs attention.
    Panes,
    /// The selected pane's sessions.
    Sessions,
    /// One session: its tasks, prompts, tool calls, and files.
    Session,
    /// Search across every local session, drawn over the columns.
    Search,
}

impl Focus {
    /// The scrollable lists, in slot order.
    pub const LISTS: [Self; 4] = [Self::Panes, Self::Sessions, Self::Session, Self::Search];

    /// The columns on screen, left to right: the panes, and the selected
    /// pane with its sessions and the one shown.
    pub const COLUMNS: [Self; 2] = [Self::Panes, Self::Session];

    /// The column on screen that holds this focus, from 0.
    #[must_use]
    pub const fn column(self) -> usize {
        match self {
            Self::Panes | Self::Search => 0,
            Self::Sessions | Self::Session => 1,
        }
    }

    /// Where this focus keeps its filter and its place in the key order.
    #[must_use]
    pub const fn index(self) -> usize {
        match self {
            Self::Panes | Self::Search => 0,
            Self::Sessions => 1,
            Self::Session => 2,
        }
    }
}

/// How the columns share the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Arrangement {
    /// The focused column takes the width; the others fold to rails.
    Rails,
    /// One column at a time across the whole width, under a path line.
    Single,
}

/// The session column's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    /// Session overview: metadata, tasks, pull requests, and last prompt.
    Overview,
    /// Conversation prompts and assistant replies.
    Prompts,
    /// Tool calls and command activity.
    Activity,
    /// Files changed and read during the session.
    Files,
}

impl Tab {
    /// Every session tab in display order.
    pub const ALL: [Self; 4] = [Self::Overview, Self::Prompts, Self::Activity, Self::Files];

    /// Display label of this tab.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Overview => "Overview",
            Self::Prompts => "Conversation",
            Self::Activity => "Activity",
            Self::Files => "Files",
        }
    }

    /// Advances or rewinds this tab by `by` positions, wrapping around.
    #[must_use]
    pub fn shift(self, by: isize) -> Self {
        let at = Self::ALL.iter().position(|tab| *tab == self).unwrap_or(0);
        let len = Self::ALL.len();
        let next = (at + len).saturating_add_signed(by) % len;
        Self::ALL.get(next).copied().unwrap_or(Self::Overview)
    }
}

/// Which of the session's files the files tab lists.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shown {
    /// Changed and read files together.
    #[default]
    All,
    /// Only files modified by the session.
    Changed,
    /// Only files read without modification.
    Read,
}

/// One Rex pane whose index lists a Claude session.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pane {
    /// Rex session ID owning the pane.
    pub session_id: String,
    /// Rex block ID of the pane.
    pub block_id: String,
    /// The session's label and the block's label, as `rawr status` names them.
    pub name: String,
    /// Current Claude Code status in this pane.
    pub status: Status,
    /// The tab that holds the pane, such as `tab 2`.
    pub tab: String,
    /// Progress percentage (0 to 100) reported by the deciding status record.
    pub progress: Option<u8>,
    /// Short status line from the deciding status record.
    pub msg: Option<String>,
    /// The pane's sessions, newest first, paired with whether a live Claude
    /// holds them.
    pub sessions: Vec<(Agent, bool)>,
    /// Whether the pane is gone: a recent session that no open pane lists.
    #[serde(default)]
    pub closed: bool,
    /// Whether the pane was opened temporarily from search results.
    #[serde(default)]
    pub opened: bool,
}

impl Pane {
    /// The newest session's title.
    #[must_use]
    pub fn title(&self) -> &str {
        self.sessions
            .first()
            .map_or(session::UNTITLED, |(agent, _)| agent.title.as_str())
    }
}

/// View state carried across a floating-window hand-off to another Rex window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Carry {
    /// The pane to select once panes arrive, by block ID.
    pub select: Option<String>,
    /// Active focus column.
    pub focus: Focus,
    /// Active column layout arrangement.
    pub arrangement: Arrangement,
    /// Active session detail tab.
    pub tab: Tab,
    /// Selected session index in the pane's session list.
    pub session: usize,
    /// Active global search query.
    pub query: String,
    /// Per-column inline filters (`[panes, sessions, session]`).
    pub filters: [String; 3],
    /// Whether untitled temporary-folder sessions are shown.
    pub show_scratch: bool,
    /// Top scroll row of the panes list.
    pub panes_top: u16,
    /// Desired column widths.
    pub wants: [u16; 3],
    /// Column drawer currently drawn out, if any.
    #[serde(default)]
    pub drawn_out: Option<Focus>,
}

/// What a connected window shows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
// ast-grep-ignore: serde-buffered-input (daemon JSONL wire protocol)
pub enum Role {
    /// Every pane, its sessions, and search.
    Full,
    /// Only the pane `block` it stands in for.
    StandIn {
        /// Rex block ID of the pane this stand-in represents.
        block: String,
    },
}

/// Whether a connected window is active and drawing or unfocused and
/// hibernating its caches and buffers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    /// Window is focused and drawing frames.
    Active,
    /// Window is unfocused and hibernated.
    Idle,
}

/// What a client sends to the daemon.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
// ast-grep-ignore: serde-buffered-input (daemon JSONL wire protocol)
pub enum ToDaemon {
    /// Initial handshake identifying protocol version, optional hand-off view,
    /// pane location, and client role.
    Hello {
        /// Wire protocol version (`PROTOCOL`).
        protocol: u32,
        /// Optional view ID carried across a window hand-off.
        view: Option<u64>,
        /// Rex pane where the window runs, if any.
        here: Option<Here>,
        /// Full window or single-pane stand-in.
        role: Role,
    },
    /// Updates whether this window is actively viewing or hibernating.
    Visibility {
        /// New window visibility state.
        visibility: Visibility,
    },
    /// The window has drawn the panes, so the window it replaces may close.
    Drawn,
    /// Show a pane in the Rex app; `carry` preserves view state for hand-off.
    GoTo {
        /// Target Rex session ID.
        session: String,
        /// Target Rex block ID.
        block: String,
        /// View state to carry to the destination window.
        carry: Carry,
    },
    /// Resume a session in its recorded pane, in a tab, or in this window.
    Resume {
        /// Session to resume.
        agent: Agent,
    },
    /// Make the window running in `block` become `claude --resume` for `agent`.
    ExecIn {
        /// Target Rex block ID.
        block: String,
        /// Session to resume.
        agent: Agent,
        /// Marker file path where the window writes its PID before exec.
        marker: PathBuf,
    },
    /// Request parsed transcript facts for `path`.
    Facts {
        /// Path to the JSONL transcript file.
        path: PathBuf,
    },
    /// Request up to `count` entries of `list` immediately before `before`.
    Older {
        /// Path to the JSONL transcript file.
        path: PathBuf,
        /// Conversation or activity list.
        list: List,
        /// Exclusive upper-bound entry ID.
        before: EntryId,
        /// Maximum entries to return.
        count: usize,
    },
    /// Request up to `count` entries of `list` immediately after `after`.
    Newer {
        /// Path to the JSONL transcript file.
        path: PathBuf,
        /// Conversation or activity list.
        list: List,
        /// Exclusive lower-bound entry ID.
        after: EntryId,
        /// Maximum entries to return.
        count: usize,
    },
    /// Request up to `count` entries of `list` nearest byte offset `at`.
    Around {
        /// Path to the JSONL transcript file.
        path: PathBuf,
        /// Conversation or activity list.
        list: List,
        /// Target byte offset in the transcript.
        at: u64,
        /// Maximum entries to return.
        count: usize,
        /// Client-assigned request identifier echoed back in
        /// [`FromDaemon::Around`].
        ask: u64,
    },
    /// Search every session matching `query`, ranking `pane`'s sessions first.
    Search {
        /// Client-assigned search generation ID.
        id: u64,
        /// Search query text.
        query: String,
        /// Optional Rex block ID whose sessions rank first.
        pane: Option<String>,
    },
    /// Suspend the live Claude Code session in `block` into a stand-in.
    Suspend {
        /// Target Rex block ID.
        block: String,
        /// Suspend even when an unsent prompt draft is detected or the screen
        /// capture cannot be read.
        #[serde(default)]
        force: bool,
    },
    /// Ask an older-protocol daemon to shut down cleanly.
    Shutdown,
}

/// What the daemon sends to a connected client.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
// ast-grep-ignore: serde-buffered-input (daemon JSONL wire protocol)
pub enum FromDaemon {
    /// Handshake accepted, with assigned view ID and optional carried state.
    Welcome {
        /// Assigned view ID for this window.
        view: u64,
        /// Carried view state from a replaced window, if any.
        carry: Option<Carry>,
        /// Whether Rex currently focuses this window's pane, when known.
        focused: Option<bool>,
    },
    /// Instruct the window to replace itself with `claude --resume`.
    Exec {
        /// Session to resume.
        agent: Agent,
        /// Optional PID marker file to write before execing.
        marker: Option<PathBuf>,
    },
    /// Reply to [`ToDaemon::ExecIn`] indicating whether a window accepted it.
    Execed {
        /// True when a window in the target pane received the exec command.
        sent: bool,
    },
    /// One-line status bar notice, such as why an action failed.
    Notice {
        /// Human-readable notice text.
        text: String,
    },
    /// A suspend request was refused because the pane holds an unsent prompt
    /// draft or its screen capture could not be read; the user may confirm a
    /// forced suspend.
    SuspendDraft {
        /// Target Rex block ID.
        block: String,
        /// Explanation shown in the app notice bar.
        reason: String,
    },
    /// Handshake rejected because the client protocol differs from `protocol`.
    Refused {
        /// Protocol version spoken by the running daemon.
        protocol: u32,
    },
    /// Current pane snapshot.
    Panes {
        /// Visible panes for this client's role.
        panes: Vec<Pane>,
    },
    /// Current Rex server connectivity state.
    Link {
        /// Reachability state.
        state: Reach,
        /// Optional error reason when offline or stale.
        reason: Option<String>,
    },
    /// Parsed transcript facts snapshot for `path`.
    Facts {
        /// Path to the JSONL transcript file.
        path: PathBuf,
        /// Parsed transcript facts.
        facts: Facts,
    },
    /// Reply to [`ToDaemon::Older`] or [`ToDaemon::Newer`].
    Page {
        /// Path to the JSONL transcript file.
        path: PathBuf,
        /// Conversation or activity list.
        list: List,
        /// Direction requested.
        way: Way,
        /// Anchor entry ID requested.
        at: EntryId,
        /// Returned entries, oldest first.
        entries: Vec<Said>,
        /// Whether additional entries exist beyond this page.
        more: bool,
        /// Error message if reading the transcript failed.
        failed: Option<String>,
    },
    /// Reply to [`ToDaemon::Around`].
    Around {
        /// Path to the JSONL transcript file.
        path: PathBuf,
        /// Conversation or activity list.
        list: List,
        /// Request ID echoed from [`ToDaemon::Around`].
        ask: u64,
        /// Returned entries, oldest first.
        entries: Vec<Said>,
        /// Whether older entries exist before this page.
        older: bool,
        /// Entry ID nearest the requested byte offset.
        place: Option<EntryId>,
        /// Error message if reading the transcript failed.
        failed: Option<String>,
    },
    /// Incremental or final search results for generation `id`.
    Hits {
        /// Search generation ID.
        id: u64,
        /// Matching session hits.
        hits: Vec<Hit>,
        /// Transcripts scanned so far.
        read: usize,
        /// Total transcripts scheduled for scanning.
        total: usize,
    },
}

/// A Rex pane, by its session and block IDs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Here {
    /// Rex session ID.
    pub session: String,
    /// Rex block ID.
    pub block: String,
}

impl Here {
    /// The pane this process runs in, from `REX_SESSION` and `REX_BLOCK`.
    #[must_use]
    pub fn current() -> Option<Self> {
        Some(Self {
            session: env::var("REX_SESSION").ok()?,
            block: env::var("REX_BLOCK").ok()?,
        })
    }
}

/// Connectivity state between the daemon and the Rex server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reach {
    /// Connected to Rex and streaming live events.
    Live,
    /// Cannot connect to the Rex server.
    Offline,
    /// Event stream ended; panes reflect the last known snapshot.
    Stale,
}

/// The folder that holds the daemon socket and start locks.
///
/// # Errors
///
/// Fails when the state directory cannot be resolved.
pub fn folder() -> Result<PathBuf> {
    index::state_dir()
}

/// Path to the daemon Unix domain socket.
///
/// # Errors
///
/// Fails when the state directory cannot be resolved.
pub fn socket() -> Result<PathBuf> {
    Ok(folder()?.join("daemon.sock"))
}

#[cfg(test)]
mod tests;
