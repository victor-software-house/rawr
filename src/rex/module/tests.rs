//! `rawr.lua` against the Clap command tree and a golden file.

use std::{env, fs};

use clap::{Arg, ArgAction, Command, CommandFactory};

use super::*;
use crate::Cli;

const GOLDEN: &str = "testdata/rex/rawr.golden.lua";
const EXE: &str = "/opt/rawr/bin/rawr";

/// The module for `EXE`, with rawr's version written as `<version>` so a
/// release does not change it.
fn rendered() -> String {
    let version = env!("CARGO_PKG_VERSION");
    render(&Cli::command(), EXE).replacen(
        &format!("Written by rawr {version}."),
        "Written by rawr <version>.",
        1,
    )
}

/// Set `RAWR_BLESS=1` to write the golden file from this run.
#[test]
fn the_module_matches_its_golden_file() {
    let path = format!("{}/{GOLDEN}", env!("CARGO_MANIFEST_DIR"));
    let lua = rendered();
    if env::var_os("RAWR_BLESS").is_some() {
        fs::write(&path, &lua).unwrap();
    }
    assert_eq!(
        lua,
        fs::read_to_string(&path).unwrap(),
        "rerun with RAWR_BLESS=1"
    );
}

#[test]
fn each_listed_command_declares_the_arguments_its_document_takes() {
    let mut command = Cli::command();
    command.build();
    let lua = rendered();
    for name in ACTIONS {
        let sub = command
            .find_subcommand(name)
            .expect("a listed command exists");
        assert!(lua.contains(&format!(r#"name = "rawr_{name}""#)), "{name}");
        for (key, slot) in slots(sub) {
            let entry = format!("{} = {}", lua_key(&key), lua_string(&slot.rex_signature()));
            assert!(lua.contains(&entry), "{name} lacks {entry}");
        }
    }
    let resume = command.find_subcommand("resume").unwrap();
    let declared: Vec<(String, String)> = slots(resume)
        .into_iter()
        .map(|(key, slot)| (key, slot.rex_signature()))
        .collect();
    let expected = [
        ("session", "string?"),
        ("pane", "string?"),
        ("tab", "boolean?"),
        ("show", "boolean?"),
        ("all", "boolean?"),
    ]
    .map(|(key, kind)| (key.to_owned(), kind.to_owned()));
    assert_eq!(declared, expected);
    let status = command.find_subcommand("status").unwrap();
    let declared: Vec<(String, String)> = slots(status)
        .into_iter()
        .map(|(key, slot)| (key, slot.rex_signature()))
        .collect();
    assert_eq!(declared, [("sessions".to_owned(), "boolean?".to_owned())]);
    for (name, expected) in [
        ("go", &[("session", "string")][..]),
        ("search", &[("words", "array"), ("pane", "string?")]),
        ("show", &[("session", "string")]),
    ] {
        let sub = command.find_subcommand(name).unwrap();
        let declared: Vec<(String, String)> = slots(sub)
            .into_iter()
            .map(|(key, slot)| (key, slot.rex_signature()))
            .collect();
        let expected: Vec<(String, String)> = expected
            .iter()
            .map(|(key, kind)| ((*key).to_owned(), (*kind).to_owned()))
            .collect();
        assert_eq!(declared, expected, "{name}");
    }
}

#[test]
fn several_values_make_an_array_and_a_required_argument_has_no_mark() {
    let mut command = Command::new("toy")
        .arg(Arg::new("tag").long("tag").action(ArgAction::Append))
        .arg(Arg::new("path").num_args(1..).required(true))
        .arg(Arg::new("hidden").long("hidden").hide(true));
    command.build();
    let types: Vec<(String, String)> = slots(&command)
        .into_iter()
        .filter(|(key, _)| key != "help")
        .map(|(key, slot)| (key, slot.rex_signature()))
        .collect();
    assert_eq!(
        types,
        [
            ("tag".to_owned(), "array?".to_owned()),
            ("path".to_owned(), "array".to_owned())
        ]
    );
}

#[test]
fn a_lua_string_escapes_what_would_end_or_hide_in_it() {
    assert_eq!(lua_string("plain"), r#""plain""#);
    assert_eq!(lua_string("a \"b\" \\ c"), "\"a \\\"b\\\" \\\\ c\"");
    assert_eq!(lua_string("one\ntwo\r\tend"), "\"one\\ntwo\\r\\tend\"");
    assert_eq!(lua_string("\u{1b}[2J"), "\"\\027[2J\"");
    assert_eq!(lua_string("\u{85}"), "\"\\194\\133\"");
    assert_eq!(lua_string("\u{4e2d}\u{6587}"), "\"\u{4e2d}\u{6587}\"");
}

#[test]
fn a_key_that_is_no_lua_name_goes_in_brackets() {
    assert_eq!(lua_key("pane"), "pane");
    assert_eq!(lua_key("dry_run"), "dry_run");
    assert_eq!(lua_key("dry-run"), r#"["dry-run"]"#);
    assert_eq!(lua_key("end"), r#"["end"]"#);
    assert_eq!(lua_key("2nd"), r#"["2nd"]"#);
}
