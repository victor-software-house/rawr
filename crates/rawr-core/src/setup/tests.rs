use std::os::unix::fs::symlink;

use ctl_fixture::{fixture, suite};
use insta::assert_snapshot;
use rstest::rstest;

use super::*;

#[test]
fn the_hook_is_added_once_and_the_rest_is_kept_in_order() {
    let suite = suite!();
    let root = suite.scenario("twice");
    let path = root.file("settings.json", fixture!("setup/settings.json").text());
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Unchanged);
    let text = root.read("settings.json");
    assert_eq!(text.matches(RECORD).count(), 1);
    let theme = text.find(r#""theme""#).unwrap();
    let hooks = text.find(r#""hooks""#).unwrap();
    let model = text.find(r#""model""#).unwrap();
    assert!(theme < hooks && hooks < model, "keys moved: {text}");
    let settings: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        settings["hooks"]["SessionStart"].as_array().unwrap().len(),
        2
    );
    assert_eq!(settings["hooks"]["Stop"], json!([]));
}

#[test]
fn a_dry_run_changes_nothing() {
    let suite = suite!();
    let root = suite.scenario("dry");
    let expected = fixture!("setup/settings.json").text();
    let path = root.file("settings.json", &expected);
    assert_eq!(claude(&path, Mode::DryRun).unwrap(), Change::WouldAdd);
    assert_eq!(root.read("settings.json"), expected);
}

#[test]
fn a_missing_file_is_created_and_a_guarded_hook_counts() {
    let suite = suite!();
    let root = suite.scenario("missing");
    let path = settings_path(root.path());
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    root.file("settings.json", fixture!("setup/guarded.json").text());
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Unchanged);
}

#[test]
fn a_symlinked_file_stays_a_symlink() {
    let suite = suite!();
    let root = suite.scenario("link");
    let path = settings_path(root.path());
    let real = root.file("real.json", fixture!("setup/settings.json").text());
    symlink(&real, &path).unwrap();
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(root.read("real.json").contains(RECORD));
}

#[test]
fn a_dangling_symlink_stays_a_symlink() {
    let suite = suite!();
    let root = suite.scenario("dangling");
    let path = settings_path(root.path());
    symlink("not-yet.json", &path).unwrap();
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(root.read("not-yet.json").contains(RECORD));
}

#[test]
fn a_private_file_stays_private_and_leaves_no_copy() {
    let suite = suite!();
    let root = suite.scenario("mode");
    let path = root.file("settings.json", fixture!("setup/settings.json").text());
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let names: Vec<_> = fs::read_dir(root.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["settings.json"]);
}

#[test]
fn a_hooks_value_claude_code_does_not_use_is_refused() {
    let suite = suite!();
    let root = suite.scenario("shape");
    let path = root.file("settings.json", r#"{"hooks": []}"#);
    let error = claude(&path, Mode::Write).expect_err("non-object hooks value is refused");
    assert_snapshot!(error.root_cause().to_string(), @"`hooks` is not an object");
    assert_eq!(root.read("settings.json"), r#"{"hooks": []}"#);
}

#[test]
fn setup_rex_writes_the_module_and_requires_it_once() {
    let suite = suite!();
    let root = suite.scenario("rex");
    let init = root.file("init.lua", r#"rex.set("theme", "dark")"#);
    assert_eq!(
        rex(&init, "-- one\n", Mode::DryRun).unwrap(),
        Change::WouldAdd
    );
    assert!(!rex_module(&init).exists());

    assert_eq!(rex(&init, "-- one\n", Mode::Write).unwrap(), Change::Added);
    assert_eq!(root.read("rawr.lua"), "-- one\n");
    assert_eq!(
        root.read("init.lua"),
        fixture!("setup/expected-init.lua").text()
    );
    assert_eq!(
        rex(&init, "-- one\n", Mode::Write).unwrap(),
        Change::Unchanged
    );

    assert_eq!(rex(&init, "-- two\n", Mode::Write).unwrap(), Change::Added);
    assert_eq!(root.read("rawr.lua"), "-- two\n");
    assert_eq!(root.read("init.lua").matches("rawr").count(), 1);
}

#[test]
fn setup_rex_creates_a_missing_init() {
    let suite = suite!();
    let root = suite.scenario("rex-new");
    let init = root.join("rex/init.lua");
    assert_eq!(rex(&init, "-- one\n", Mode::Write).unwrap(), Change::Added);
    assert_eq!(root.read("rex/init.lua"), format!("{REQUIRE}\n"));
}

#[rstest]
#[case::single_quotes_no_parens("require 'rawr'")]
#[case::assigned_double_quotes(r#"local r = require "rawr""#)]
#[case::spaced_parens(r#"  require( "rawr" )"#)]
fn requires_rawr_matches_lua_require_forms(#[case] line: &str) {
    assert!(requires_rawr(line), "{line}");
}

#[rstest]
#[case::commented(r#"-- require("rawr")"#)]
#[case::different_module(r#"require("rawrx")"#)]
#[case::print_call(r#"print("rawr")"#)]
fn requires_rawr_ignores_non_require_lines(#[case] line: &str) {
    assert!(!requires_rawr(line), "{line}");
}
