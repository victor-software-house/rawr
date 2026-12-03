//! Structured CLI command outcomes and `ctl-core` presentation.

use ctl_core::prelude::*;
use ctl_core::shell::Script;
use rawr_core::setup::{self, Change};
use rawr_core::status as core_status;
use rawr_daemon::{resume, suspend};
use rawr_rex::{go, status};
use serde::Serialize;

use crate::{present, search, show};

/// What a command reports.
#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub(crate) enum Outcome {
    /// `record` stored the session, or had no pane to store it for.
    Recorded,
    /// The app needs a terminal and has none.
    Nothing,
    /// The app closed, or `--startup` had nothing to offer.
    Closed,
    /// `status` listed the panes that have a session.
    Status { panes: Vec<status::Row> },
    /// `status --sessions` listed the sessions the panes recorded.
    Sessions {
        sessions: Vec<core_status::sessions::Recorded>,
    },
    /// `resume` resumed a session in a pane or a new tab.
    Resumed(resume::Resumed),
    /// `resume --all` went through every pane that has a session.
    ResumedAll { panes: Vec<resume::all::Row> },
    /// `suspend <target>` suspended or previewed one pane.
    Suspended(suspend::Row),
    /// `suspend --idle` evaluated every eligible idle pane.
    SuspendedIdle { panes: Vec<suspend::Row> },
    /// `go` showed a session's pane in the Rex app.
    Go(go::Went),
    /// `search` listed the sessions that match.
    Search { matches: Vec<search::Match> },
    /// `show` read what the session panel shows.
    Show(Box<show::Panel>),
    /// `setup` checked or changed a settings file.
    Setup { change: Change, path: String },
    /// `setup rex` checked or wrote `rawr.lua` and its `require`.
    RexSetup {
        change: Change,
        module: String,
        init: String,
    },
    /// `init` printed a shell's startup hook script.
    Init(Script),
    /// `completion` printed a shell's registration script.
    Completion(Script),
}

impl Present for Outcome {
    fn present(&self) -> Document {
        match self {
            Self::Recorded | Self::Nothing | Self::Closed => Document::new(),
            Self::Status { panes } if panes.is_empty() => Document::new(),
            Self::Status { panes } => Document::new().table(present::status_table(panes)),
            Self::Sessions { sessions } if sessions.is_empty() => Document::new(),
            Self::Sessions { sessions } => Document::new().table(present::sessions_table(sessions)),
            Self::Resumed(resumed) => Document::new().verbatim(resumed.line()),
            Self::ResumedAll { panes } if panes.is_empty() => Document::new(),
            Self::ResumedAll { panes } => Document::new().table(present::resume_all_table(panes)),
            Self::Suspended(row) => Document::new().verbatim(row.line()),
            Self::SuspendedIdle { panes } if panes.is_empty() => Document::new(),
            Self::SuspendedIdle { panes } => Document::new().table(present::suspend_table(panes)),
            Self::Go(went) => Document::new().verbatim(went.line()),
            Self::Search { matches } if matches.is_empty() => Document::new(),
            Self::Search { matches } => Document::new().table(search::table(matches)),
            Self::Show(panel) => panel.document(),
            Self::Setup { change, path } => Document::new().verbatim(match change {
                Change::Added => format!("Added the `{}` hook to {path}", setup::RECORD),
                Change::WouldAdd => format!("Would add the `{}` hook to {path}", setup::RECORD),
                Change::Unchanged => format!("{path} already runs `{}`", setup::RECORD),
            }),
            Self::RexSetup {
                change,
                module,
                init,
            } => Document::new().verbatim(match change {
                Change::Added => {
                    format!("Wrote the rawr actions to {module}, which {init} requires")
                }
                Change::WouldAdd => {
                    format!("Would write the rawr actions to {module} and require them from {init}")
                }
                Change::Unchanged => format!("{module} is current, and {init} requires it"),
            }),
            Self::Init(script) | Self::Completion(script) => script.present(),
        }
    }

    fn exit_code(&self) -> u8 {
        match self {
            Self::ResumedAll { panes } => u8::from(panes.iter().any(resume::all::Row::failed)),
            Self::Recorded
            | Self::Closed
            | Self::Status { panes: _ }
            | Self::Sessions { sessions: _ }
            | Self::Resumed(_)
            | Self::Suspended(_)
            | Self::SuspendedIdle { panes: _ }
            | Self::Go(_)
            | Self::Search { matches: _ }
            | Self::Show(_)
            | Self::Setup { change: _, path: _ }
            | Self::RexSetup {
                change: _,
                module: _,
                init: _,
            }
            | Self::Init(_)
            | Self::Completion(_) => 0,
            Self::Nothing => 1,
        }
    }
}
