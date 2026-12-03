use super::has_prompt_draft;

#[test]
fn empty_prompt_box_has_no_draft() {
    let screen = [
        "────────────────────",
        "❯ ",
        "────────────────────",
        "  bypass permissions on",
    ]
    .join("\n");
    assert!(!has_prompt_draft(&screen));
}

#[test]
fn dim_suggestion_in_prompt_box_is_not_a_draft() {
    let prompt_line = format!("❯ \x1b[2m{}\x1b[0m", r#"Try "fix the build""#);
    let screen = [
        "────────────────────",
        prompt_line.as_str(),
        "────────────────────",
        "  status line",
    ]
    .join("\n");
    assert!(!has_prompt_draft(&screen));
}

#[test]
fn unstyled_user_text_in_prompt_box_is_a_draft() {
    let screen = [
        "────────────────────",
        "❯ please refactor the parser",
        "────────────────────",
        "  status line",
    ]
    .join("\n");
    assert!(has_prompt_draft(&screen));
}

#[test]
fn multiline_draft_above_bottom_rule_is_detected() {
    let screen = [
        "────────────────────",
        "❯ ",
        "  second line of draft",
        "────────────────────",
        "  status line",
    ]
    .join("\n");
    assert!(has_prompt_draft(&screen));
}

#[test]
fn missing_prompt_box_fails_closed() {
    let screen = ["Allow Bash(rm -rf /tmp/demo)?", "  1. Yes", "  2. No"].join("\n");
    assert!(has_prompt_draft(&screen));
}
