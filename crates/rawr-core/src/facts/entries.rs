use indoc::indoc;
use rstest::rstest;

use super::{EntryRole, said_as};

fn shown(text: &str) -> Option<(EntryRole, String, Option<String>)> {
    said_as(text)
}

#[test]
fn user_lines_show_as_claude_code_draws_them() {
    assert_eq!(
        shown("fix the build"),
        Some((EntryRole::Prompt, "fix the build".to_owned(), None))
    );
    assert_eq!(
        shown(indoc! {"
            <command-message>review</command-message>
            <command-name>/review</command-name>
            <command-args>42</command-args>"}),
        Some((EntryRole::Command, "/review 42".to_owned(), None))
    );
    assert_eq!(
        shown("<bash-input>ls -la</bash-input>"),
        Some((EntryRole::Shell, "ls -la".to_owned(), None))
    );
    assert_eq!(
        shown(indoc! {"
            <task-notification>
            <task-id>b1</task-id>
            <status>completed</status>
            <summary>Build finished</summary>
            </task-notification>"}),
        Some((
            EntryRole::Ended {
                status: "completed".to_owned()
            },
            "Build finished".to_owned(),
            None
        ))
    );
    assert_eq!(
        shown(indoc! {r#"
            Another Claude session sent a message:
            <cross-session-message from-name="notes">Done with the draft</cross-session-message>"#}),
        Some((
            EntryRole::Message {
                from: "notes".to_owned()
            },
            "Done with the draft".to_owned(),
            None
        ))
    );
    assert_eq!(
        shown(indoc! {r#"
            <teammate-message teammate_id="writer" summary="Draft ready">
            The draft is in place.
            </teammate-message>"#}),
        Some((
            EntryRole::Message {
                from: "writer".to_owned()
            },
            "Draft ready".to_owned(),
            Some("The draft is in place.".to_owned())
        ))
    );
    assert_eq!(
        shown("[Request interrupted by user]"),
        Some((EntryRole::Interrupted, "Interrupted".to_owned(), None))
    );
    assert_eq!(
        shown("<bash-stdout>out</bash-stdout><bash-stderr></bash-stderr>"),
        None
    );
    assert_eq!(
        shown("<local-command-caveat>Caveat</local-command-caveat>"),
        None
    );
    assert_eq!(
        shown(indoc! {"
            <task-notification>
            <tool-use-id>t1</tool-use-id>
            <task-type>tool_call</task-type>
            <summary>x</summary></task-notification>"}),
        None
    );
}

#[rstest]
#[case::empty("", None)]
#[case::no_content("(no content)", None)]
#[case::interrupted_tool_use(
    "[Request interrupted by user for tool use]",
    Some((EntryRole::Interrupted, "Interrupted", None))
)]
#[case::memory_input(
    "<user-memory-input>keep verify green</user-memory-input>",
    Some((EntryRole::Memory, "keep verify green", None))
)]
#[case::skill_command_fallback_name(
    "<command-message>rust-projects</command-message><skill-format>true</skill-format>",
    Some((EntryRole::Command, "Skill(rust-projects)", None))
)]
#[case::teammate_without_summary(
    r#"<teammate-message teammate_id="worker">Ready to review</teammate-message>"#,
    Some((EntryRole::Message { from: "worker".to_owned() }, "Ready to review", None))
)]
#[case::cross_session_from_socket_path(
    indoc! {r#"
        Another Claude session sent a message:
        <cross-session-message from="/tmp/agents/worker.sock">Done</cross-session-message>"#},
    Some((EntryRole::Message { from: "worker".to_owned() }, "Done", None))
)]
#[case::cross_session_default_peer(
    "<cross-session-message>Ping</cross-session-message>",
    Some((EntryRole::Message { from: "peer".to_owned() }, "Ping", None))
)]
#[case::channel_with_user(
    indoc! {r#"
        A message arrived from slack:
        <channel source="mcp:slack" user="alice">Build green</channel>"#},
    Some((EntryRole::Relayed { from: "slack · alice".to_owned() }, "Build green", None))
)]
#[case::channel_without_user(
    r#"<channel source="mcp:irc">Hello</channel>"#,
    Some((EntryRole::Relayed { from: "irc".to_owned() }, "Hello", None))
)]
fn said_as_handles_remaining_user_entry_forms(
    #[case] input: &str,
    #[case] expected: Option<(EntryRole, &str, Option<&str>)>,
) {
    let expected =
        expected.map(|(role, text, more)| (role, text.to_owned(), more.map(str::to_owned)));
    assert_eq!(shown(input), expected);
}

#[rstest]
#[case::idle_failed(
    r#"<teammate-message teammate_id="ci">{"type":"idle_notification","idleReason":"failed","failureReason":"tests failed","result":"full log"}</teammate-message>"#,
    Some((EntryRole::Idle { from: "ci".to_owned(), how: "failed".to_owned() }, "tests failed", Some("full log")))
)]
#[case::idle_interrupted(
    r#"<teammate-message teammate_id="ci">{"type":"idle_notification","idleReason":"interrupted","result":"single line"}</teammate-message>"#,
    Some((EntryRole::Idle { from: "ci".to_owned(), how: "was interrupted".to_owned() }, "single line", Some("single line")))
)]
#[case::idle_default(
    r#"<teammate-message teammate_id="ci">{"type":"idle_notification","summary":"done"}</teammate-message>"#,
    Some((EntryRole::Idle { from: "ci".to_owned(), how: "finished".to_owned() }, "done", None))
)]
#[case::task_completed(
    r#"<teammate-message teammate_id="dev">{"type":"task_completed","taskId":7,"taskSubject":"ship"}</teammate-message>"#,
    Some((EntryRole::Message { from: "dev".to_owned() }, "Completed task #7 (ship)", None))
)]
#[case::shutdown_approved(
    r#"<teammate-message teammate_id="dev">{"type":"shutdown_approved"}</teammate-message>"#,
    None
)]
#[case::shutdown_request(
    r#"<teammate-message teammate_id="lead">{"type":"shutdown_request","reason":"done"}</teammate-message>"#,
    Some((EntryRole::Message { from: "lead".to_owned() }, "Shutdown request: done", None))
)]
#[case::shutdown_rejected(
    r#"<teammate-message teammate_id="dev">{"type":"shutdown_rejected","reason":"busy"}</teammate-message>"#,
    Some((EntryRole::Message { from: "dev".to_owned() }, "Shutdown rejected: busy", None))
)]
#[case::plan_approval_request(
    r#"<teammate-message teammate_id="dev">{"type":"plan_approval_request","planContent":"step 1"}</teammate-message>"#,
    Some((EntryRole::Message { from: "dev".to_owned() }, "Plan approval request", Some("step 1")))
)]
#[case::plan_approved(
    r#"<teammate-message teammate_id="lead">{"type":"plan_approval_response","approved":true,"feedback":"ship it"}</teammate-message>"#,
    Some((EntryRole::Message { from: "lead".to_owned() }, "✓ Plan approved", Some("ship it")))
)]
#[case::plan_rejected(
    r#"<teammate-message teammate_id="lead">{"type":"plan_approval_response","approved":false,"feedback":"add tests"}</teammate-message>"#,
    Some((EntryRole::Message { from: "lead".to_owned() }, "✗ Plan rejected", Some("add tests")))
)]
#[case::task_assignment(
    r#"<teammate-message teammate_id="lead">{"type":"task_assignment","taskId":"3","subject":"cover lines","description":"details"}</teammate-message>"#,
    Some((EntryRole::Message { from: "lead".to_owned() }, "Task #3 assigned: cover lines", Some("details")))
)]
#[case::unknown_note_content(
    r#"<teammate-message teammate_id="dev">{"type":"custom","content":"hello"}</teammate-message>"#,
    Some((EntryRole::Message { from: "dev".to_owned() }, "hello", None))
)]
fn said_as_formats_teammate_json_notes(
    #[case] input: &str,
    #[case] expected: Option<(EntryRole, &str, Option<&str>)>,
) {
    let expected =
        expected.map(|(role, text, more)| (role, text.to_owned(), more.map(str::to_owned)));
    assert_eq!(shown(input), expected);
}
