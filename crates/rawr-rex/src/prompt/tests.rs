use indoc::{formatdoc, indoc};

use super::has_prompt_draft;

#[test]
fn empty_prompt_box_has_no_draft() {
    let screen = indoc! {"
        ────────────────────
        ❯
        ────────────────────
          bypass permissions on
    "};
    assert!(!has_prompt_draft(screen));
}

#[test]
fn dim_suggestion_in_prompt_box_is_not_a_draft() {
    let suggestion = r#"Try "fix the build""#;
    let screen = formatdoc! {"
        ────────────────────
        ❯ \x1b[2m{suggestion}\x1b[0m
        ────────────────────
          status line
    "};
    assert!(!has_prompt_draft(&screen));
}

#[test]
fn unstyled_user_text_in_prompt_box_is_a_draft() {
    let screen = indoc! {"
        ────────────────────
        ❯ please refactor the parser
        ────────────────────
          status line
    "};
    assert!(has_prompt_draft(screen));
}

#[test]
fn multiline_draft_above_bottom_rule_is_detected() {
    let screen = indoc! {"
        ────────────────────
        ❯
          second line of draft
        ────────────────────
          status line
    "};
    assert!(has_prompt_draft(screen));
}

#[test]
fn missing_prompt_box_fails_closed() {
    let screen = indoc! {"
        Allow Bash(rm -rf /tmp/demo)?
          1. Yes
          2. No
    "};
    assert!(has_prompt_draft(screen));
}
