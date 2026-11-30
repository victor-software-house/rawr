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
        Action::GoTo { .. } => Some("go"),
        Action::Search => Some("search"),
        Action::OpenFile(_) => Some("show"),
        Action::None | Action::Quit | Action::FilterFolder(_) | Action::Wheel(..) => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use clap::CommandFactory;

    use super::*;
    use crate::Cli;
    use crate::app::state::Focus;
    use crate::session::Agent;

    fn agent() -> Agent {
        Agent {
            session_id: "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned(),
            cwd: "/work/shop".to_owned(),
            title: "Fix the cart".to_owned(),
            idle: None,
            transcript: PathBuf::from("/work/shop/t.jsonl"),
        }
    }

    /// Each action with the command the map names for it.
    fn mapped() -> Vec<(Action, Option<&'static str>)> {
        vec![
            (Action::Resume(agent()), Some("resume")),
            (
                Action::GoTo {
                    session_id: "session:0190a000-0000-7000-8000-00000000000a".to_owned(),
                    block_id: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
                },
                Some("go"),
            ),
            (Action::Search, Some("search")),
            (Action::OpenFile(0), Some("show")),
            (Action::None, None),
            (Action::Quit, None),
            (Action::FilterFolder(0), None),
            (Action::Wheel(Focus::Panes, 3), None),
        ]
    }

    #[test]
    fn each_action_names_the_command_that_does_the_same() {
        for (action, expected) in mapped() {
            assert_eq!(command(&action), expected, "{action:?}");
        }
    }

    #[test]
    fn each_named_command_is_in_the_command_line() {
        let mut cli = Cli::command();
        cli.build();
        for (action, _) in mapped() {
            if let Some(name) = command(&action) {
                assert!(
                    cli.find_subcommand(name).is_some(),
                    "rawr has no `{name}` command, which {action:?} names"
                );
            }
        }
    }
}
