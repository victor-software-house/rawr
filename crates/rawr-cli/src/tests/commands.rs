use std::path::PathBuf;

use clap::CommandFactory;
use rawr_app::commands::command;
use rawr_app::state::{Action, Focus};
use rawr_core::session::Agent;

use crate::Cli;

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
        (
            Action::Suspend {
                block_id: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
                force: false,
            },
            Some("suspend"),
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
