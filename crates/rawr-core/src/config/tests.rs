use ctl_core::input::InputError;
use ctl_fixture::suite;
use indoc::{formatdoc, indoc};
use rstest::rstest;

use super::*;

/// Loads `text` as the config file `config.yaml` in a folder of its own.
fn load(name: &str, text: &str) -> Result<Config> {
    let suite = suite!();
    let root = suite.scenario(name);
    let path = root.file("config.yaml", text);
    Config::load_from(&path)
}

fn seconds(count: u64) -> Duration {
    Duration::from_secs(count)
}

#[test]
fn an_absent_file_holds_the_defaults() {
    let suite = suite!();
    let root = suite.scenario("absent");
    let config = Config::load_from(&root.join("config.yaml")).unwrap();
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
    .downcast::<InputError>()
    .expect("an InputError");
    assert!(error.name.ends_with("config.yaml"), "{}", error.name);
    assert_eq!(error.problems.len(), 1);
    let problem = error.problems.first().expect("a problem");
    assert_eq!(problem.line, Some(2));
    assert_eq!(problem.field, "history.per_pane");
    assert_eq!(problem.message, "must be at least 1");
}

#[rstest]
#[case::none("none", "0s")]
#[case::minus("minus", "-5m")]
#[case::unit("unit", "5")]
#[case::word("word", "soon")]
fn a_bad_duration_names_the_file_and_line(#[case] name: &str, #[case] value: &str) {
    let error = load(
        name,
        &formatdoc! {"
            restart:
              wait: {value}
        "},
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("config.yaml:2:"), "{value}: {error}");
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

#[test]
fn suspend_defaults_disable_auto_suspend_and_set_five_second_grace() {
    let config = load("suspend-defaults", "{}\n").unwrap();
    assert_eq!(config.suspend.after, None);
    assert_eq!(config.suspend.grace, seconds(5));
}

#[test]
fn suspend_parses_after_and_grace() {
    let config = load(
        "suspend-values",
        indoc! {"
            suspend:
              after: 24h
              grace: 10s
        "},
    )
    .unwrap();
    assert_eq!(config.suspend.after, Some(seconds(24 * 3600)));
    assert_eq!(config.suspend.grace, seconds(10));
}

#[rstest]
#[case::zero_after(
    "suspend-zero-after",
    indoc! {"
        suspend:
          after: 0s
    "}
)]
#[case::zero_grace(
    "suspend-zero-grace",
    indoc! {"
        suspend:
          grace: 0s
    "}
)]
fn suspend_rejects_zero_duration_in_yaml(#[case] name: &str, #[case] body: &str) {
    let error = load(name, body).unwrap_err().to_string();
    assert!(error.contains("config.yaml:2:"), "{name}: {error}");
}

#[rstest]
#[case::zero_after(Some(Duration::ZERO), Duration::from_secs(5), "after")]
#[case::zero_grace(None, Duration::ZERO, "grace")]
fn suspend_validation_rejects_zero_duration(
    #[case] after: Option<Duration>,
    #[case] grace: Duration,
    #[case] expected_field: &str,
) {
    let suspend = Suspend { after, grace };
    let report = suspend.validate().expect_err("zero duration is refused");
    let entries: Vec<(String, String)> = report
        .iter()
        .map(|(path, err)| (path.to_string(), err.message().to_owned()))
        .collect();
    assert_eq!(
        entries,
        [(
            expected_field.to_owned(),
            "must be longer than zero".to_owned(),
        )]
    );
}

#[test]
fn parse_positive_duration_accepts_days_and_rejects_overflow() {
    assert_eq!(parse_positive_duration("2d"), Ok(Duration::from_hours(48)));
    assert_eq!(
        parse_positive_duration("18446744073709551615m"),
        Err("`18446744073709551615m` is too long".to_owned())
    );
}
