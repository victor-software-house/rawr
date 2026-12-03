use std::time::{Duration, UNIX_EPOCH};

use serde_json::Value;

use super::*;

const HELLO: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/daemon/hello.json"
));
const HELLO_BEFORE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/daemon/hello-before-protocol.json"
));
const REFUSED: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/daemon/refused.json"
));
const REFUSED_BEFORE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/testdata/daemon/refused-before-protocol.json"
));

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
        matches!(
            hello,
            ToDaemon::Hello {
                build: _,
                protocol: 0,
                view: _,
                here: _,
                role: _,
            }
        ),
        "{hello:?}"
    );
    let refused: FromDaemon = serde_json::from_str(REFUSED_BEFORE).expect("a refusal");
    assert!(
        matches!(
            refused,
            FromDaemon::Refused {
                build: _,
                protocol: 0,
            }
        ),
        "{refused:?}"
    );
}
