use ctl_core::prelude::*;
use rawr_core::session;
use rawr_core::status::Status;
use rawr_daemon::resume::all::{Fate, Row as ResumeAllRow};
use rawr_rex::status::Row as StatusRow;

use super::{resume_all_table, status_cells, status_table};

#[test]
fn a_long_title_wraps_at_80_columns_and_keeps_every_word() {
    let title =
        "Move the checkout service onto the new payments queue and retire the old worker pool";
    let rows = [StatusRow {
        pane: "work/shell".to_owned(),
        title: title.to_owned(),
        folder: "/work/shop".to_owned(),
        status: Status::Working,
        session: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".to_owned(),
    }];
    let text = Document::new()
        .table(status_table(&rows))
        .render(RenderOptions::new(ColorMode::Never).width(80));
    assert!(
        text.lines().all(|line| line.chars().count() <= 80),
        "{text}"
    );
    assert!(!text.contains('…'), "{text}");
    let words: Vec<&str> = text.split_whitespace().collect();
    for word in title.split_whitespace() {
        assert!(words.contains(&word), "{word} is missing from {text}");
    }
}

#[test]
fn the_folder_is_a_hyperlink_where_colour_is_forced_and_text_elsewhere() {
    let row = |folder: &str| StatusRow {
        pane: "work/shell".to_owned(),
        title: "Fix checkout".to_owned(),
        folder: folder.to_owned(),
        status: Status::Idle,
        session: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".to_owned(),
    };
    let render = |color, folder: &str| {
        Document::new()
            .table(status_table(&[row(folder)]))
            .render(RenderOptions::new(color).width(200))
    };
    let linked = render(ColorMode::Always, "/work/shop");
    assert!(
        linked.contains("\u{1b}]8;;file:///work/shop\u{1b}\\/work/shop\u{1b}]8;;\u{1b}\\"),
        "{linked:?}"
    );
    let plain = render(ColorMode::Never, "/work/shop");
    assert!(
        plain.contains("/work/shop") && !plain.contains('\u{1b}'),
        "{plain:?}"
    );
    let relative = render(ColorMode::Always, "work/shop");
    assert!(!relative.contains("]8;;file"), "{relative:?}");
}

#[test]
fn the_status_and_an_untitled_session_carry_their_roles() {
    let roles = [
        (Status::Working, Role::Success),
        (Status::NeedsPermission, Role::Warning),
        (Status::NeedsAnswer, Role::Warning),
        (Status::NeedsLogin, Role::Warning),
        (Status::NeedsInput, Role::Warning),
        (Status::Failed, Role::Error),
        (Status::Done, Role::Metavar),
        (Status::Idle, Role::Muted),
        (Status::Stopped, Role::Muted),
    ];
    let row = |title: &str, status| StatusRow {
        pane: "work/shell".to_owned(),
        title: title.to_owned(),
        folder: "/work/shop".to_owned(),
        status,
        session: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".to_owned(),
    };
    for (status, role) in roles {
        let made = status_cells(&row("Fix checkout", status));
        let [status_span] = made[3].spans() else {
            panic!("the status cell is one span");
        };
        assert_eq!(status_span.role(), role, "{status:?}");
        assert_eq!(status_span.text(), status.word());
    }
    let titled = status_cells(&row("Fix checkout", Status::Idle));
    assert_eq!(titled[1].spans()[0].role(), Role::Plain);
    let untitled = status_cells(&row(session::UNTITLED, Status::Idle));
    assert_eq!(untitled[1].spans()[0].role(), Role::Muted);
}

#[test]
fn resume_all_table_renders_outcomes_and_reasons() {
    let rows = vec![
        ResumeAllRow {
            session: Some("0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned()),
            block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01".to_owned(),
            outcome: Fate::Resumed,
            reason: None,
        },
        ResumeAllRow {
            session: Some("1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11".to_owned()),
            block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02".to_owned(),
            outcome: Fate::Skipped,
            reason: Some("a running Claude has the session open".to_owned()),
        },
    ];
    let text = Document::new()
        .table(resume_all_table(&rows))
        .render(RenderOptions::new(ColorMode::Never).width(200));
    for cell in [
        "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10",
        "Resumed",
        "Skipped",
        "a running Claude has",
    ] {
        assert!(text.contains(cell), "{cell} is missing from {text}");
    }
}
