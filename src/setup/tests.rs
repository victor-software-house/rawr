use std::os::unix::fs::symlink;

use indoc::indoc;

use super::*;

fn fixture(name: &str, text: Option<&str>) -> PathBuf {
    let dir = env::temp_dir().join(format!("rawr-setup-{name}-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = settings_path(&dir);
    if let Some(text) = text {
        fs::write(&path, text).unwrap();
    }
    path
}

const SETTINGS: &str = indoc! {r#"
    {
      "theme": "dark",
      "hooks": {
        "SessionStart": [
          { "hooks": [{ "type": "command", "command": "echo hi" }] }
        ],
        "Stop": []
      },
      "model": "opus"
    }
"#};

#[test]
fn the_hook_is_added_once_and_the_rest_is_kept_in_order() {
    let path = fixture("twice", Some(SETTINGS));
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Unchanged);
    let text = fs::read_to_string(&path).unwrap();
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
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_dry_run_changes_nothing() {
    let path = fixture("dry", Some(SETTINGS));
    assert_eq!(claude(&path, Mode::DryRun).unwrap(), Change::WouldAdd);
    assert_eq!(fs::read_to_string(&path).unwrap(), SETTINGS);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_missing_file_is_created_and_a_guarded_hook_counts() {
    let path = fixture("missing", None);
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    let guarded = indoc! {r#"
        {"hooks":{"SessionStart":[{"hooks":[{"type":"command","command":"command -v rawr >/dev/null && exec rawr record"}]}]}}
    "#};
    fs::write(&path, guarded).unwrap();
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Unchanged);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_symlinked_file_stays_a_symlink() {
    let path = fixture("link", None);
    let real = path.with_file_name("real.json");
    fs::write(&real, SETTINGS).unwrap();
    symlink(&real, &path).unwrap();
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(fs::read_to_string(&real).unwrap().contains(RECORD));
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_dangling_symlink_stays_a_symlink() {
    let path = fixture("dangling", None);
    let real = path.with_file_name("not-yet.json");
    symlink("not-yet.json", &path).unwrap();
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    assert!(
        fs::symlink_metadata(&path)
            .unwrap()
            .file_type()
            .is_symlink()
    );
    assert!(fs::read_to_string(&real).unwrap().contains(RECORD));
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_private_file_stays_private_and_leaves_no_copy() {
    let path = fixture("mode", Some(SETTINGS));
    fs::set_permissions(&path, Permissions::from_mode(0o600)).unwrap();
    assert_eq!(claude(&path, Mode::Write).unwrap(), Change::Added);
    let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600);
    let names: Vec<_> = fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(names, ["settings.json"]);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_hooks_value_claude_code_does_not_use_is_refused() {
    let path = fixture("shape", Some(r#"{"hooks": []}"#));
    let _ = claude(&path, Mode::Write).expect_err("non-object hooks value is refused");
    assert_eq!(fs::read_to_string(&path).unwrap(), r#"{"hooks": []}"#);
    fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn setup_rex_writes_the_module_and_requires_it_once() {
    let dir = env::temp_dir().join(format!("rawr-setup-rex-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let init = dir.join("init.lua");
    fs::write(&init, r#"rex.set("theme", "dark")"#).unwrap();
    assert_eq!(
        rex(&init, "-- one\n", Mode::DryRun).unwrap(),
        Change::WouldAdd
    );
    assert!(!rex_module(&init).exists());

    assert_eq!(rex(&init, "-- one\n", Mode::Write).unwrap(), Change::Added);
    assert_eq!(fs::read_to_string(rex_module(&init)).unwrap(), "-- one\n");
    assert_eq!(
        fs::read_to_string(&init).unwrap(),
        indoc! {r#"
            rex.set("theme", "dark")
            require("rawr")
        "#}
    );
    assert_eq!(
        rex(&init, "-- one\n", Mode::Write).unwrap(),
        Change::Unchanged
    );

    assert_eq!(rex(&init, "-- two\n", Mode::Write).unwrap(), Change::Added);
    assert_eq!(fs::read_to_string(rex_module(&init)).unwrap(), "-- two\n");
    assert_eq!(
        fs::read_to_string(&init).unwrap().matches("rawr").count(),
        1
    );
    fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn setup_rex_creates_a_missing_init_and_counts_any_require_form() {
    let dir = env::temp_dir().join(format!("rawr-setup-rex-new-{}", process::id()));
    let init = dir.join("rex/init.lua");
    assert_eq!(rex(&init, "-- one\n", Mode::Write).unwrap(), Change::Added);
    assert_eq!(fs::read_to_string(&init).unwrap(), "require(\"rawr\")\n");
    for line in [
        "require 'rawr'",
        r#"local r = require "rawr""#,
        r#"  require( "rawr" )"#,
    ] {
        assert!(requires_rawr(line), "{line}");
    }
    for line in [
        r#"-- require("rawr")"#,
        r#"require("rawrx")"#,
        r#"print("rawr")"#,
    ] {
        assert!(!requires_rawr(line), "{line}");
    }
    fs::remove_dir_all(&dir).unwrap();
}
