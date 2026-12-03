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
        shown(indoc::indoc! {"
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
        shown(indoc::indoc! {"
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
        shown(indoc::indoc! {r#"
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
        shown(indoc::indoc! {r#"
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
        shown(indoc::indoc! {"
            <task-notification>
            <tool-use-id>t1</tool-use-id>
            <task-type>tool_call</task-type>
            <summary>x</summary></task-notification>"}),
        None
    );
}
