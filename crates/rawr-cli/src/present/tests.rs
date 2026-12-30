use ctl_core::{
    document::{Block, Link},
    prelude::{ColorMode, RenderOptions, Role, Text},
};
use insta::assert_snapshot;
use rawr_core::{session, status::Status};
use rawr_daemon::{
    resume::all::{Fate, Row as ResumeAllRow},
    suspend::{Fate as SuspendFate, Row as SuspendRow},
};
use rawr_rex::status::Row as StatusRow;
use rstest::rstest;

use super::{
    format_idle_seconds, path_text, resume_all_document, sessions_document, status_document,
    status_text, suspend_document, title_text, url_text,
};

fn status_row(title: &str, folder: &str, status: Status) -> StatusRow {
    StatusRow {
        pane: "work/shell".to_owned(),
        title: title.to_owned(),
        folder: folder.to_owned(),
        status,
        session: "6f1c2a90-3b7e-4d21-9c55-0a8e4f7b1d33".to_owned(),
        block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".to_owned(),
    }
}

#[test]
fn empty_tables_produce_empty_documents() {
    assert!(status_document(&[]).is_empty());
    assert!(sessions_document(&[]).is_empty());
    assert!(resume_all_document(&[]).is_empty());
    assert!(suspend_document(&[]).is_empty());
}

#[test]
fn a_long_title_wraps_at_80_columns_and_keeps_every_word() {
    let title =
        "Move the checkout service onto the new payments queue and retire the old worker pool";
    let rows = [status_row(title, "/work/shop", Status::Working)];
    let text = status_document(&rows).render(RenderOptions::new(ColorMode::Never).width(80));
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

#[rstest]
#[case::absolute("/work/shop", Some("file:///work/shop"))]
#[case::relative("work/shop", None)]
fn path_text_links_only_absolute_paths(#[case] path: &str, #[case] expected_url: Option<&str>) {
    let text = path_text(path);
    let [span] = text.spans() else {
        panic!("path_text produces one span");
    };
    assert_eq!(span.text(), path);
    assert_eq!(span.link().map(Link::as_str), expected_url);
}

#[rstest]
#[case::https(
    "https://github.com/acme/shop/pull/42",
    Some("https://github.com/acme/shop/pull/42")
)]
#[case::invalid("not a url", None)]
fn url_text_links_only_valid_urls(#[case] url: &str, #[case] expected: Option<&str>) {
    let text = url_text(url);
    let [span] = text.spans() else {
        panic!("url_text produces one span");
    };
    assert_eq!(span.text(), url);
    assert_eq!(span.link().map(Link::as_str), expected);
}

#[test]
fn absolute_folder_renders_as_osc8_hyperlink_when_color_is_forced() {
    let linked = status_document(&[status_row("Fix checkout", "/work/shop", Status::Idle)])
        .render(RenderOptions::new(ColorMode::Always).width(200));
    assert!(
        linked.contains("\u{1b}]8;;file:///work/shop\u{1b}\\/work/shop\u{1b}]8;;\u{1b}\\"),
        "{linked:?}"
    );
}

#[test]
fn plain_status_table_emits_no_escape_sequences() {
    let plain = status_document(&[status_row("Fix checkout", "/work/shop", Status::Idle)])
        .render(RenderOptions::new(ColorMode::Never).width(200));
    assert!(!plain.contains('\u{1b}'), "{plain:?}");
    assert!(plain.contains("/work/shop"), "{plain:?}");
}

#[test]
fn relative_folder_emits_no_file_hyperlink_when_color_is_forced() {
    let relative = status_document(&[status_row("Fix checkout", "work/shop", Status::Idle)])
        .render(RenderOptions::new(ColorMode::Always).width(200));
    assert!(!relative.contains("]8;;file"), "{relative:?}");
}

#[rstest]
#[case::working(Status::Working, Role::Success)]
#[case::needs_permission(Status::NeedsPermission, Role::Warning)]
#[case::needs_answer(Status::NeedsAnswer, Role::Warning)]
#[case::needs_login(Status::NeedsLogin, Role::Warning)]
#[case::needs_input(Status::NeedsInput, Role::Warning)]
#[case::failed(Status::Failed, Role::Error)]
#[case::done(Status::Done, Role::Metavar)]
#[case::idle(Status::Idle, Role::Muted)]
#[case::stopped(Status::Stopped, Role::Muted)]
fn status_text_carries_its_role(#[case] status: Status, #[case] expected_role: Role) {
    let made = status_text(status);
    let [status_span] = made.spans() else {
        panic!("the status cell is one span");
    };
    assert_eq!(status_span.role(), expected_role, "{status:?}");
    assert_eq!(status_span.text(), status.word());
}

#[rstest]
#[case::titled("Fix checkout", Role::Plain)]
#[case::untitled(session::UNTITLED, Role::Muted)]
fn title_text_mutes_only_untitled_sessions(#[case] title: &str, #[case] expected_role: Role) {
    let made = title_text(title);
    let [span] = made.spans() else {
        panic!("the title cell is one span");
    };
    assert_eq!(span.role(), expected_role);
    assert_eq!(span.text(), title);
}

#[rstest]
#[case::zero(0, "0s")]
#[case::seconds(45, "45s")]
#[case::fifty_nine(59, "59s")]
#[case::one_minute(60, "1m")]
#[case::minutes(120, "2m")]
#[case::one_hour(3600, "1h")]
#[case::hours(7200, "2h")]
#[case::one_day(86_400, "1d")]
#[case::days(172_800, "2d")]
fn format_idle_seconds_picks_largest_whole_unit(#[case] secs: u64, #[case] expected: &str) {
    assert_eq!(format_idle_seconds(secs), expected);
}

#[test]
fn suspend_document_builds_rows_for_all_fates_and_idle_units() {
    let rows = [
        SuspendRow {
            block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01".to_owned(),
            session: "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned(),
            title: "Fix checkout".to_owned(),
            idle_secs: Some(90_000),
            outcome: SuspendFate::Suspended,
            reason: None,
        },
        SuspendRow {
            block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02".to_owned(),
            session: "1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11".to_owned(),
            title: "Add metrics".to_owned(),
            idle_secs: Some(7200),
            outcome: SuspendFate::WouldSuspend,
            reason: None,
        },
        SuspendRow {
            block: "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f03".to_owned(),
            session: "2b5e8c31-6daf-4042-9c73-4f8bae1d6022".to_owned(),
            title: "Draft reply".to_owned(),
            idle_secs: None,
            outcome: SuspendFate::Skipped,
            reason: Some("unsent prompt draft".to_owned()),
        },
    ];
    let doc = suspend_document(&rows);
    let [Block::Table(table)] = doc.blocks() else {
        panic!("suspend_document emits one table block");
    };
    let headers: Vec<String> = table.headers().iter().map(Text::plain_text).collect();
    assert_eq!(headers, ["Session", "Block", "Idle", "Outcome", "Reason"]);
    let cells: Vec<Vec<String>> = table
        .rows()
        .iter()
        .map(|row| row.iter().map(Text::plain_text).collect())
        .collect();
    assert_eq!(
        cells,
        vec![
            vec![
                "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10",
                "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01",
                "1d",
                "suspended",
                "",
            ],
            vec![
                "1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11",
                "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02",
                "2h",
                "would suspend",
                "",
            ],
            vec![
                "2b5e8c31-6daf-4042-9c73-4f8bae1d6022",
                "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f03",
                "",
                "skipped",
                "unsent prompt draft",
            ],
        ]
    );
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
    let text = resume_all_document(&rows).render(RenderOptions::new(ColorMode::Never).width(200));
    assert_snapshot!("resume_all_table", text);
}
