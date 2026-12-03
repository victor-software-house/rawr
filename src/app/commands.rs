//! The rawr command that does what an app action does.
//!
//! An app operation that reaches outside the window runs the same function
//! from its key and from a command. The match below names no wildcard arm, so
//! a new [`Action`] does not compile until it says which command, if any,
//! triggers the same operation.

use super::state::Action;

/// The command, by its name under `rawr`, that triggers the same operation as
/// `action`; `None` when the action changes only the window's own view.
///
/// `OpenFile` maps to `show`, whose lists name the files; `open <path>` then
/// opens one.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "a test checks each name against the command line; the match checks each action"
    )
)]
pub(crate) const fn command(action: &Action) -> Option<&'static str> {
    match action {
        Action::Resume(_) => Some("resume"),
        Action::GoTo {
            session_id: _,
            block_id: _,
        } => Some("go"),
        Action::Search => Some("search"),
        Action::OpenFile(_) => Some("show"),
        Action::None | Action::Quit | Action::FilterFolder(_) | Action::Wheel(..) => None,
    }
}

#[cfg(test)]
mod tests;
