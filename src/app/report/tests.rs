use super::*;

fn report(state: State, title: &str, msg: &str) -> Report {
    Report {
        state,
        title: title.to_owned(),
        msg: msg.to_owned(),
    }
}

#[test]
fn an_idle_report_matches_the_protocol() {
    let report = report(State::Idle, "rawr", "Every pane and session");
    assert_eq!(
        report.sequence(),
        b"\x1b]7501;state=idle:id=rawr:app=rawr:title=cmF3cg==:msg=RXZlcnkgcGFuZSBhbmQgc2Vzc2lvbg==\x1b\\"
    );
}

#[test]
fn a_blocked_report_omits_category() {
    let report = report(State::Blocked, "rawr", "An agent needs you");
    assert_eq!(
        report.sequence(),
        b"\x1b]7501;state=blocked:id=rawr:app=rawr:title=cmF3cg==:msg=QW4gYWdlbnQgbmVlZHMgeW91\x1b\\"
    );
}

#[test]
fn a_report_is_sent_only_when_it_changes() {
    let mut reporter = Reporter::default();
    let idle = report(State::Idle, "rawr", "Every pane and session");
    assert!(reporter.next(idle.clone()).is_some());
    assert_eq!(reporter.next(idle), None);
    let blocked = report(State::Blocked, "rawr", "An agent needs you");
    assert!(reporter.next(blocked).is_some());
}

#[test]
fn a_title_is_cut_on_a_character_boundary() {
    assert_eq!(
        one_line(&"€".repeat(65), TITLE_BYTES),
        "€".repeat(64),
        "65 characters of 3 bytes are 195 bytes, past the 192 the protocol allows"
    );
    assert_eq!(
        one_line("fix\u{1b}[2J\tbuild", TITLE_BYTES),
        "fix [2J build"
    );
}

#[test]
fn base64_matches_the_standard_alphabet() {
    assert_eq!(base64("rawr"), "cmF3cg==");
    assert_eq!(
        base64("Resume a Claude Code session"),
        "UmVzdW1lIGEgQ2xhdWRlIENvZGUgc2Vzc2lvbg=="
    );
    assert_eq!(base64("ab"), "YWI=");
    assert_eq!(base64("abc"), "YWJj");
}
