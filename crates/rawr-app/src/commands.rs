//! The rawr command that does what an app action does.
//!
//! An app operation that reaches outside the window runs the same function
//! from its key and from a command. The match below names no wildcard arm, so
//! a new [`Action`] does not compile until it says which command, if any,
//! triggers the same operation.

use crate::state::Action;

/// The command, by its name under `rawr`, that triggers the same operation as
/// `action`; `None` when the action changes only the window's own view.
///
/// `OpenFile` maps to `show`, whose lists name the files; `open <path>` then
/// opens one.
#[must_use]
pub const fn command(action: &Action) -> Option<&'static str> {
    match action {
        Action::Resume(_) => Some("resume"),
        Action::GoTo {
            session_id: _,
            block_id: _,
        } => Some("go"),
        Action::Suspend {
            block_id: _,
            force: _,
        } => Some("suspend"),
        Action::Search => Some("search"),
        Action::OpenFile(_) => Some("show"),
        Action::None | Action::Quit | Action::FilterFolder(_) | Action::Wheel(..) => None,
    }
}
