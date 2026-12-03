use std::{fs, process};

use ctl_core::indoc;

use super::*;

/// Loads `text` as the config file `config.yaml` in a folder of its own.
fn load(name: &str, text: &str) -> Result<Config> {
    let dir = env::temp_dir().join(format!("rawr-config-{name}-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("config.yaml");
    fs::write(&path, text).unwrap();
    let loaded = Config::load_from(&path);
    fs::remove_dir_all(&dir).unwrap();
    loaded
}

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

#[test]
fn an_absent_file_holds_the_defaults() {
    let dir = env::temp_dir().join(format!("rawr-config-absent-{}", process::id()));
    let config = Config::load_from(&dir.join("config.yaml")).unwrap();
    assert_eq!(config.history.per_pane, 5);
    assert_eq!(config.restart.wait, seconds(300));
    assert_eq!(config.drain.interrupt, seconds(120));
    assert_eq!(config.drain.grace, seconds(60));
    assert_eq!(config.files.opening_for(Some("PDF")), Opening::Open);
    assert_eq!(config.files.opening_for(Some("py")), Opening::Text);
    assert_eq!(config.files.opening_for(Some("command")), Opening::Reveal);
    assert_eq!(config.files.opening_for(None), Opening::Text);
    assert!(config.files.reveal_runnable);
}

#[test]
fn a_file_chooses_how_each_kind_opens() {
    let config = load(
        "files",
        indoc! {"
            files:
              open: [.command, png]
              text: []
              no_extension: reveal
              other: open
              reveal_runnable: false
        "},
    )
    .unwrap();
    let files = &config.files;
    assert_eq!(files.opening_for(Some("command")), Opening::Open);
    assert_eq!(files.opening_for(Some("rs")), Opening::Open);
    assert_eq!(files.opening_for(None), Opening::Reveal);
    assert!(!files.reveal_runnable);
}

#[test]
fn an_unknown_opening_names_the_file_and_line() {
    let error = load(
        "opening",
        indoc! {"
            files:
              other: run
        "},
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("config.yaml:2:"), "{error}");
}

#[test]
fn a_file_sets_only_the_keys_it_names() {
    let config = load(
        "partial",
        indoc! {"
            history:
              per_pane: 8
            drain:
              grace: 90s
        "},
    )
    .unwrap();
    assert_eq!(config.history.per_pane, 8);
    assert_eq!(config.restart.wait, seconds(300));
    assert_eq!(config.drain.interrupt, seconds(120));
    assert_eq!(config.drain.grace, seconds(90));
}

#[test]
fn durations_take_seconds_minutes_and_hours() {
    let config = load(
        "units",
        indoc! {"
            restart:
              wait: 2h
            drain:
              interrupt: 45s
              grace: 3m
        "},
    )
    .unwrap();
    assert_eq!(config.restart.wait, seconds(7200));
    assert_eq!(config.drain.interrupt, seconds(45));
    assert_eq!(config.drain.grace, seconds(180));
}

#[test]
fn a_negative_per_pane_names_the_file_and_line() {
    let error = load(
        "negative",
        indoc! {"
            history:
              per_pane: -1
        "},
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("config.yaml:2:"), "{error}");
}

#[test]
fn a_zero_bound_names_the_file_and_line() {
    let error = load(
        "zero-per-pane",
        indoc! {"
            history:
              per_pane: 0
        "},
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("config.yaml:2:"), "{error}");
    assert!(error.contains("history.per_pane"), "{error}");
}

#[test]
fn a_bad_duration_names_the_file_and_line() {
    for (name, value) in [
        ("none", "0s"),
        ("minus", "-5m"),
        ("unit", "5"),
        ("word", "soon"),
    ] {
        let error = load(
            name,
            &indoc::formatdoc! {"
                restart:
                  wait: {value}
            "},
        )
        .unwrap_err()
        .to_string();
        assert!(error.contains("config.yaml:2:"), "{value}: {error}");
    }
}

#[test]
fn an_unknown_key_names_the_file_and_line() {
    let error = load(
        "unknown",
        indoc! {"
            history:
              per_pane: 5
              depth: 2
        "},
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("config.yaml:3:"), "{error}");
}
