//! Pure Claude Code pane status vocabulary and recorded-session listings.

use serde::{Deserialize, Serialize};

pub mod sessions;

/// What a pane's Claude is doing, one word for every state and kind the
/// Program Status Protocol has.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// `blocked` with `kind=permission`: approval to do something.
    NeedsPermission,
    /// `blocked` with `kind=question`: an answer the user must type.
    NeedsAnswer,
    /// `blocked` with `kind=auth`: a login, token or credential.
    NeedsLogin,
    /// `blocked` with no kind, or one the protocol does not name.
    NeedsInput,
    /// `error`: failed and stopped.
    Failed,
    /// `done`: finished a piece of work the user has not looked at yet.
    Done,
    /// `working`, at the root or in any child record.
    Working,
    /// `idle`: at rest, waiting for the next instruction.
    Idle,
    /// No Claude reports a status in the pane, though its index lists a
    /// session.
    Stopped,
}

impl Status {
    /// The word `rawr status` shows.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::NeedsPermission => "Needs permission",
            Self::NeedsAnswer => "Needs an answer",
            Self::NeedsLogin => "Needs login",
            Self::NeedsInput => "Needs input",
            Self::Failed => "Failed",
            Self::Done => "Done",
            Self::Working => "Working",
            Self::Idle => "Idle",
            Self::Stopped => "Stopped",
        }
    }

    /// Whether the user has to act before the pane's Claude can go on.
    #[must_use]
    pub const fn needs_user(self) -> bool {
        match self {
            Self::NeedsPermission | Self::NeedsAnswer | Self::NeedsLogin | Self::NeedsInput => true,
            Self::Failed | Self::Done | Self::Working | Self::Idle | Self::Stopped => false,
        }
    }
}
