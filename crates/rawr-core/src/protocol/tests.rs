use ctl_fixture::fixture;
use rstest::rstest;
use serde_json::Value;

use super::*;

fn json(text: &str) -> Value {
    serde_json::from_str(text).expect("the fixture is JSON")
}

/// A change to one of these shapes, or to what a message means, bumps
/// `PROTOCOL` in the same change; AGENTS.md rule 6 says so. The fixtures
/// and `protocol` below name version 1, so a bump alone changes neither.
#[test]
fn hello_and_refused_keep_the_shape_protocol_1_gave_them() {
    let hello = ToDaemon::Hello {
        protocol: 1,
        view: Some(7),
        here: Some(Here {
            session: "session:0190a000-0000-7000-8000-00000000000a".to_owned(),
            block: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
        }),
        role: Role::Full,
    };
    assert_eq!(
        serde_json::to_value(&hello).expect("a hello"),
        json(&fixture!("daemon/hello.json").text())
    );
    let refused = FromDaemon::Refused { protocol: 1 };
    assert_eq!(
        serde_json::to_value(&refused).expect("a refusal"),
        json(&fixture!("daemon/refused.json").text())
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

#[rstest]
#[case::next(Tab::Overview, 1, Tab::Prompts)]
#[case::wrap_forward(Tab::Files, 1, Tab::Overview)]
#[case::previous(Tab::Activity, -1, Tab::Prompts)]
#[case::wrap_backward(Tab::Overview, -1, Tab::Files)]
fn tab_shift_wraps_across_all_tabs(#[case] start: Tab, #[case] by: isize, #[case] expected: Tab) {
    assert_eq!(start.shift(by), expected);
}
