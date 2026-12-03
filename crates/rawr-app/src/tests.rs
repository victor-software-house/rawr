use std::fs::{self, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process;
use std::time::Duration;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rawr_core::config::{Files, Opening};
use rawr_core::status::Status;

use super::*;
use crate::history::History;
use crate::layouts::Layouts;
use crate::state::fixtures::pane;

/// A file called `name` with permission `mode` in a folder of its own.
fn file_with(folder: &str, name: &str, mode: u32) -> PathBuf {
    let dir = env::temp_dir().join(format!("rawr-app-{folder}-{}", process::id()));
    fs::create_dir_all(&dir).expect("make the folder");
    let path = dir.join(name);
    fs::write(&path, "x").expect("write the file");
    fs::set_permissions(&path, Permissions::from_mode(mode)).expect("set the mode");
    path
}

#[test]
fn a_folder_is_revealed() {
    let dir = env::temp_dir().join(format!("rawr-app-bundle-{}", process::id()));
    fs::create_dir_all(&dir).expect("make the folder");
    assert_eq!(
        opening(&dir, &Files::default()),
        (Opening::Reveal, Rule::Runnable)
    );
    let _ = fs::remove_dir_all(dir);
}

#[test]
fn a_file_with_an_execute_bit_is_revealed_regardless_of_extension() {
    let path = file_with("exec", "notes.md", 0o755);
    assert_eq!(
        opening(&path, &Files::default()),
        (Opening::Reveal, Rule::Runnable)
    );
    let files = Files {
        reveal_runnable: false,
        ..Files::default()
    };
    assert_eq!(opening(&path, &files), (Opening::Text, Rule::Extension));
    let _ = fs::remove_file(path);
}

#[test]
fn only_listed_kinds_open() {
    for (name, how) in [
        ("x.COMMAND", Opening::Reveal),
        ("x.dmg", Opening::Reveal),
        ("x.jnlp", Opening::Reveal),
        ("x.term", Opening::Reveal),
        ("x.desktop", Opening::Reveal),
        ("x.fileloc", Opening::Reveal),
        ("notes.rs", Opening::Text),
        ("script.py", Opening::Text),
        ("Makefile", Opening::Text),
        ("shot.PNG", Opening::Open),
        ("paper.pdf", Opening::Open),
    ] {
        let path = file_with("types", name, 0o644);
        assert_eq!(opening(&path, &Files::default()).0, how, "{name}");
        let _ = fs::remove_file(path);
    }
}

#[test]
fn a_revealed_file_names_the_setting_that_revealed_it() {
    assert!(reveal_reason(Rule::Runnable, Opening::Reveal).contains("files.reveal_runnable"));
    assert!(reveal_reason(Rule::NoExtension, Opening::Reveal).contains("files.no_extension"));
    assert!(reveal_reason(Rule::Extension, Opening::Reveal).contains("files.open"));
    assert!(reveal_reason(Rule::Extension, Opening::Text).contains("as text"));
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
    assert_eq!(moves[state::slot(Focus::Session)], 2);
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
    let text = String::from_utf8(bytes).expect("a report is text");
    // base64 of "Fix checkout"; "rawr" is cmF3cg==.
    assert!(text.contains(":app=rawr:"), "{text:?}");
    assert!(text.contains(":title=Rml4IGNoZWNrb3V0:"), "{text:?}");
    assert!(!text.contains("title=cmF3cg=="), "{text:?}");
    assert!(text.starts_with("\x1b]7501;state=idle:"), "{text:?}");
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
    let mut histories = HashMap::from([(path.clone(), History::default())]);
    let mut layouts = Layouts::default();
    layouts.show(&path, 80);
    let mut asked = Some(path.clone());
    let mut shown_path = Some(path);
    hibernate_caches(&mut histories, &mut layouts, &mut asked, &mut shown_path);
    assert!(histories.is_empty());
    assert_eq!(histories.capacity(), 0);
    assert!(asked.is_none());
    assert!(shown_path.is_none());
}
