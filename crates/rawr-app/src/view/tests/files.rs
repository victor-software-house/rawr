use std::env;

use ratatui::text::Line;
use rawr_core::facts::Facts;
use rstest::rstest;

use crate::{
    state::{App, Focus, Shown, Target},
    view::{
        files::{files, short_folder},
        format::Rows,
    },
};

fn sample_facts() -> Facts {
    Facts {
        files: vec![
            ("/work/shop/src/lib.rs".to_owned(), 3),
            ("/work/shop/Makefile".to_owned(), 1),
            ("/tmp/scratch-changed.log".to_owned(), 1),
        ],
        read: vec![
            // Duplicate of changed file: should appear only under changed.
            ("/work/shop/src/lib.rs".to_owned(), 2),
            ("/work/shop/Cargo.toml".to_owned(), 4),
            ("/work/shop/src/main.rs".to_owned(), 1),
            ("/tmp/scratch-read.log".to_owned(), 2),
        ],
        ..Facts::default()
    }
}

fn render_files(app: &App, facts: &Facts, width: usize) -> (Vec<String>, Rows) {
    let mut lines: Vec<Line<'static>> = Vec::new();
    let mut rows = Rows::new();
    files(&mut lines, &mut rows, app, facts, "/work/shop", width);
    let rendered = lines.iter().map(ToString::to_string).collect();
    (rendered, rows)
}

#[rstest]
#[case::all(Shown::All, &["lib.rs", "Makefile", "Cargo.toml", "main.rs"])]
#[case::changed(Shown::Changed, &["lib.rs", "Makefile"])]
#[case::read(Shown::Read, &["Cargo.toml", "main.rs"])]
fn files_tab_renders_chips_and_filters_by_scope(
    #[case] scope: Shown,
    #[case] expected_names: &[&str],
) {
    let mut app = App::new(None);
    app.files_shown = scope;
    app.hover = Some(Target::FileScope(Shown::Read));
    let facts = sample_facts();
    let (rendered, rows) = render_files(&app, &facts, 100);

    // First row carries the scope chips and extension chips.
    assert_eq!(
        rendered[0],
        match scope {
            Shown::All => " All 4   Changed 2   Read 2     .rs 2   .toml 1   Makefile 1 ",
            Shown::Changed => " All 4   Changed 2   Read 2     .rs 1   Makefile 1 ",
            Shown::Read => " All 4   Changed 2   Read 2     .rs 1   .toml 1 ",
        }
    );
    assert_eq!(
        rendered.iter().any(|line| line.starts_with("Read  ")),
        scope == Shown::All
    );

    let file_rows: Vec<&str> = rows
        .iter()
        .filter_map(|(row, _, target)| {
            let Target::File(_) = target else {
                return None;
            };
            rendered.get(*row).map(String::as_str)
        })
        .collect();
    let shown_names: Vec<&str> = file_rows
        .iter()
        .filter_map(|line| line.split_whitespace().nth(1))
        .collect();
    assert_eq!(shown_names, expected_names);
}

#[test]
fn files_tab_toggles_scratch_files_extension_filter_and_hover_targets() {
    let mut app = App::new(None);
    app.hover = Some(Target::ScratchFiles);
    let facts = sample_facts();

    // Hidden scratch files show an expand row at the bottom.
    let (hidden, rows) = render_files(&app, &facts, 100);
    assert_eq!(
        hidden.last().map(String::as_str),
        Some("  + 2 files in temporary folders")
    );
    assert!(
        rows.iter()
            .any(|(_, _, target)| *target == Target::ScratchFiles)
    );

    // Enabling `show_scratch_files` reveals temp files and switches to hide
    // text.
    app.show_scratch_files = true;
    app.hover = Some(Target::File(0));
    let (shown, rows) = render_files(&app, &facts, 100);
    assert_eq!(
        shown.last().map(String::as_str),
        Some("  − hide 2 files in temporary folders")
    );

    // Filtering by an extension chip narrows listed rows to that extension.
    let ext_key = rows
        .iter()
        .find_map(|(_, _, target)| {
            let Target::FileExtension(key) = target else {
                return None;
            };
            Some(*key)
        })
        .expect("at least one extension chip");
    app.file_extension = Some(ext_key);
    app.hover = Some(Target::Folder(0));
    let (filtered, filtered_rows) = render_files(&app, &facts, 100);
    let names: Vec<&str> = filtered_rows
        .iter()
        .filter_map(|(row, _, target)| {
            let Target::File(_) = target else {
                return None;
            };
            filtered.get(*row)?.split_whitespace().nth(1)
        })
        .collect();
    assert_eq!(names, ["scratch-changed.log", "scratch-read.log"]);

    // Session filter narrows matching paths and narrow width clips chips.
    *app.filter_mut(Focus::Session) = "Cargo".to_owned();
    app.file_extension = None;
    let (narrow, _) = render_files(&app, &facts, 24);
    assert_eq!(narrow[0].trim_end(), " All 1   Changed 0");
}

#[rstest]
#[case::same_as_cwd("/work/shop", "/work/shop", 40, ".")]
#[case::inside_cwd("/work/shop/src/view", "/work/shop", 40, "src/view")]
#[case::outside_cwd("/etc/nginx/conf.d", "/work/shop", 40, "/etc/nginx/conf.d")]
#[case::empty_cwd("", "", 40, ".")]
#[case::empty_cwd_with_folder("src/view", "", 40, "src/view")]
#[case::shrink_middle(
    "/etc/.config/nginx/sites/enabled",
    "/work/shop",
    18,
    "/e/.c/n/s/enabled"
)]
#[case::truncate_extreme("/etc/very-long-leaf-directory-name", "/work/shop", 12, "…ectory-name")]
fn short_folder_abbreviates_paths_to_fit_room(
    #[case] folder: &str,
    #[case] cwd: &str,
    #[case] room: usize,
    #[case] expected: &str,
) {
    assert_eq!(short_folder(folder, cwd, room), expected);
}

#[test]
fn short_folder_replaces_home_prefix_with_tilde() {
    let Some(home) = env::var("HOME").ok().filter(|home| !home.is_empty()) else {
        return;
    };
    assert_eq!(short_folder(&home, "/work/shop", 40), "~");
    assert_eq!(
        short_folder(&format!("{home}/docs/notes"), "/work/shop", 40),
        "~/docs/notes"
    );
}
