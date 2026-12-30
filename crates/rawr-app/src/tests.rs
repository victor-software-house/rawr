use std::{
    fs::{self, Permissions},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    time::Duration,
};

use ctl_fixture::{Root, suite};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rawr_core::{
    config::{Files, Opening},
    status::Status,
};
use rstest::rstest;

use super::*;
use crate::{history::History, layouts::Layouts, state::fixtures::pane};

/// A file called `name` with permission `mode` inside `root`.
fn file_with(root: &Root<'_>, name: &str, mode: u32) -> PathBuf {
    let path = root.file(name, "x");
    fs::set_permissions(&path, Permissions::from_mode(mode)).expect("set the mode");
    path
}

#[test]
fn a_folder_is_revealed() {
    let suite = suite!();
    let root = suite.scenario("bundle");
    assert_eq!(
        opening(root.path(), &Files::default()),
        (Opening::Reveal, Rule::Runnable)
    );
}

#[test]
fn a_file_with_an_execute_bit_is_revealed_regardless_of_extension() {
    let suite = suite!();
    let root = suite.scenario("exec");
    let path = file_with(&root, "notes.md", 0o755);
    assert_eq!(
        opening(&path, &Files::default()),
        (Opening::Reveal, Rule::Runnable)
    );
    let files = Files {
        reveal_runnable: false,
        ..Files::default()
    };
    assert_eq!(opening(&path, &files), (Opening::Text, Rule::Extension));
}

#[rstest]
#[case::command("x.COMMAND", Opening::Reveal)]
#[case::dmg("x.dmg", Opening::Reveal)]
#[case::jnlp("x.jnlp", Opening::Reveal)]
#[case::term("x.term", Opening::Reveal)]
#[case::desktop("x.desktop", Opening::Reveal)]
#[case::fileloc("x.fileloc", Opening::Reveal)]
#[case::rust("notes.rs", Opening::Text)]
#[case::python("script.py", Opening::Text)]
#[case::makefile("Makefile", Opening::Text)]
#[case::png("shot.PNG", Opening::Open)]
#[case::pdf("paper.pdf", Opening::Open)]
fn only_listed_kinds_open(#[case] name: &str, #[case] how: Opening) {
    let suite = suite!();
    let root = suite.scenario("types");
    let path = file_with(&root, name, 0o644);
    assert_eq!(opening(&path, &Files::default()).0, how, "{name}");
}

#[rstest]
#[case::runnable(
    Rule::Runnable,
    Opening::Reveal,
    "it is a folder or has an execute bit; set files.reveal_runnable to false in config.yaml to open it"
)]
#[case::no_extension(
    Rule::NoExtension,
    Opening::Reveal,
    "set files.no_extension in config.yaml to open files with no extension"
)]
#[case::extension(
    Rule::Extension,
    Opening::Reveal,
    "add its extension to files.open or files.text in config.yaml to open it"
)]
#[case::text_fallback(
    Rule::Extension,
    Opening::Text,
    "this system cannot open a file as text"
)]
fn a_revealed_file_names_the_setting_that_revealed_it(
    #[case] rule: Rule,
    #[case] configured: Opening,
    #[case] expected: &str,
) {
    assert_eq!(reveal_reason(rule, configured), expected);
}

/// A report, then a key that switches the tab, then a report, in one batch:
/// the key sets the scroll another way, so the report read before it is
/// dropped and the one read after it moves the list.
#[test]
fn a_reset_drops_the_wheel_reports_read_before_it_only() {
    let t0 = Instant::now();
    let ms = Duration::from_millis;
    let mut app = App::new(None);
    app.set_panes(vec![pane(
        "block-a",
        "alpha/one",
        Status::Idle,
        &["Fix login"],
    )]);
    let mut pacer = Pacer::new(t0);
    let wheel = |at| Wheel {
        list: Focus::Session,
        rows: 2,
        at,
    };
    let mut reports = vec![wheel(t0)];
    app.on_key(KeyEvent::new(KeyCode::Char(']'), KeyModifiers::NONE));
    pacer.reset(&app.take_cleared(), &mut reports);
    reports.push(wheel(t0 + ms(1)));
    let moves = pacer
        .wake(&Wake {
            now: t0 + ms(1),
            reports: &reports,
            urgent: false,
            dirty: false,
            moving: false,
        })
        .expect("a frame");
    assert_eq!(*moves.get(Focus::Session), 2);
}

/// Whether the full app sends a report for each list of panes, shown in
/// turn with these statuses.
fn sends(lists: &[&[Status]]) -> Vec<bool> {
    let mut app = App::new(None);
    let mut reporter = Reporter::default();
    lists
        .iter()
        .map(|statuses| {
            let panes = statuses
                .iter()
                .enumerate()
                .map(|(place, status)| {
                    pane(
                        &format!("block-{place}"),
                        &format!("work/{place}"),
                        *status,
                        &["Fix checkout"],
                    )
                })
                .collect();
            app.set_panes(panes);
            reporter.next(own_status(&app)).is_some()
        })
        .collect()
}

#[test]
fn the_full_app_sends_nothing_while_no_pane_needs_the_user() {
    let lists: [&[Status]; 3] = [
        &[Status::Idle],
        &[Status::Idle, Status::Working],
        &[Status::Working, Status::Working],
    ];
    assert_eq!(sends(&lists), [true, false, false]);
}

#[test]
fn the_full_app_sends_only_when_it_flips_between_idle_and_blocked() {
    let lists: [&[Status]; 5] = [
        &[Status::NeedsInput],
        &[Status::NeedsInput, Status::NeedsPermission],
        &[Status::NeedsInput, Status::NeedsPermission, Status::Working],
        &[Status::Working, Status::Idle],
        &[Status::Working, Status::NeedsLogin],
    ];
    assert_eq!(sends(&lists), [true, false, false, true, true]);
}

#[test]
fn a_stand_ins_one_report_carries_its_session_title() {
    let mut reporter = Reporter::default();
    let bytes = reporter
        .next(stand_in_status("Fix checkout"))
        .expect("the first report goes out");
    assert_eq!(
        bytes,
        b"\x1b]7501;state=idle:id=rawr:app=rawr:title=Rml4IGNoZWNrb3V0:msg=ciByZXN1bWVzIGl0IGhlcmU=\x1b\\"
    );
}

#[test]
fn unchanged_stopped_pane_does_not_refresh_facts() {
    let stopped = pane("block-a", "alpha/one", Status::Stopped, &["Fix login"]);
    let working = pane("block-a", "alpha/one", Status::Working, &["Fix login"]);
    let updated = pane(
        "block-a",
        "alpha/one",
        Status::Stopped,
        &["Fix login", "Add test"],
    );
    assert!(!should_refresh_facts(Some(&stopped), Some(&stopped)));
    assert!(should_refresh_facts(None, Some(&stopped)));
    assert!(should_refresh_facts(Some(&working), Some(&working)));
    assert!(should_refresh_facts(Some(&stopped), Some(&working)));
    assert!(should_refresh_facts(Some(&stopped), Some(&updated)));
    assert!(!should_refresh_facts(Some(&stopped), None));
}

#[test]
fn hibernate_caches_clears_histories_layouts_and_tracking() {
    let path = PathBuf::from("/work/session.jsonl");
    let mut histories = BTreeMap::from([(path.clone(), History::default())]);
    let mut layouts = Layouts::default();
    layouts.show(&path, 80);
    let mut asked = Some(path.clone());
    let mut shown_path = Some(path);
    hibernate_caches(&mut histories, &mut layouts, &mut asked, &mut shown_path);
    assert!(histories.is_empty());
    assert!(asked.is_none());
    assert!(shown_path.is_none());
}
