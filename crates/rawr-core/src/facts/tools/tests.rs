use std::env;

use rstest::rstest;

use super::{EntryRole, Part, Place, Stretch, Task, call, shown_path};
use crate::facts::stretch::tasks;

fn run_call(stretch: &mut Stretch, raw: &str) {
    let part: Part<'_> = serde_json::from_str(raw).expect("valid tool_use part");
    let mut place = Place::new(0);
    call(stretch, None, Some("/work/app"), &part, &mut place);
}

#[test]
fn call_records_numeric_task_update_and_notebook_edit() {
    let mut stretch = Stretch::default();
    run_call(
        &mut stretch,
        r#"{"type":"tool_use","name":"TaskCreate","input":{"subject":"ship"}}"#,
    );
    run_call(
        &mut stretch,
        r#"{"type":"tool_use","name":"TaskUpdate","input":{"taskId":1,"status":"completed","subject":"shipped"}}"#,
    );
    run_call(
        &mut stretch,
        r#"{"type":"tool_use","name":"TaskUpdate","input":{}}"#,
    );
    assert_eq!(
        tasks(&stretch.ops),
        [Task {
            id: "1".to_owned(),
            subject: "shipped".to_owned(),
            status: "completed".to_owned(),
        }]
    );

    run_call(
        &mut stretch,
        r#"{"type":"tool_use","id":"nb1","name":"NotebookEdit","input":{"notebook_path":"/work/app/analysis.ipynb"}}"#,
    );
    assert_eq!(
        stretch.facts.files,
        [("/work/app/analysis.ipynb".to_owned(), 1)]
    );
    assert_eq!(stretch.facts.activity.len(), 1);
    let entry = &stretch.facts.activity[0];
    assert_eq!(
        entry.role,
        EntryRole::Tool {
            name: "Edit Notebook".to_owned(),
        }
    );
    assert_eq!(entry.text, "analysis.ipynb");
}

#[rstest]
#[case::send_message_string(
    r#"{"type":"tool_use","name":"SendMessage","input":{"to":"reviewer","message":"please check"}}"#,
    "SendMessage",
    "reviewer",
    Some("please check")
)]
#[case::send_message_object(
    r#"{"type":"tool_use","name":"SendMessage","input":{"to":"reviewer","message":{"ok":true}}}"#,
    "SendMessage",
    "reviewer",
    Some(r#"{"ok":true}"#)
)]
#[case::send_message_empty(
    r#"{"type":"tool_use","name":"SendMessage","input":{"to":"reviewer"}}"#,
    "SendMessage",
    "reviewer",
    None
)]
#[case::mcp_tool_fields(
    r#"{"type":"tool_use","name":"mcp__github__list_prs","input":{"repo":"acme/demo","limit":5}}"#,
    "github - list_prs (MCP)",
    r#"repo: "acme/demo", limit: 5"#,
    None
)]
#[case::unknown_tool_fields(
    r#"{"type":"tool_use","name":"CustomCheck","input":{"target":"api"}}"#,
    "CustomCheck",
    r#"target: "api""#,
    None
)]
#[case::unknown_tool_description(
    r#"{"type":"tool_use","name":"CustomCheck","input":{"description":"run check"}}"#,
    "CustomCheck",
    "run check",
    None
)]
#[case::read_with_pages(
    r#"{"type":"tool_use","name":"Read","input":{"file_path":"/work/app/doc.pdf","pages":"1-3"}}"#,
    "Read",
    "doc.pdf · pages 1-3",
    None
)]
#[case::grep_with_path(
    r#"{"type":"tool_use","name":"Grep","input":{"pattern":"fn main","path":"/work/app/src"}}"#,
    "Search",
    r#"pattern: "fn main", path: "src""#,
    None
)]
#[case::agent_subagent(
    r#"{"type":"tool_use","name":"Agent","input":{"subagent_type":"Explore","description":"find callers","prompt":"search repo"}}"#,
    "Explore",
    "find callers",
    Some("search repo")
)]
#[case::web_fetch(
    r#"{"type":"tool_use","name":"WebFetch","input":{"url":"https://example.com"}}"#,
    "Fetch",
    "https://example.com",
    None
)]
#[case::web_search(
    r#"{"type":"tool_use","name":"WebSearch","input":{"query":"rust 1.101"}}"#,
    "Web Search",
    r#""rust 1.101""#,
    None
)]
#[case::skill(
    r#"{"type":"tool_use","name":"Skill","input":{"skill":"/review"}}"#,
    "Skill",
    "review",
    None
)]
#[case::edit_create(
    r#"{"type":"tool_use","name":"Edit","input":{"file_path":"/work/app/new.rs","old_string":""}}"#,
    "Create",
    "new.rs",
    None
)]
fn call_formats_tool_activity_rows(
    #[case] raw: &str,
    #[case] expected_tool: &str,
    #[case] expected_text: &str,
    #[case] expected_more: Option<&str>,
) {
    let mut stretch = Stretch::default();
    run_call(&mut stretch, raw);
    assert_eq!(stretch.facts.activity.len(), 1);
    let entry = &stretch.facts.activity[0];
    assert_eq!(
        entry.role,
        EntryRole::Tool {
            name: expected_tool.to_owned(),
        }
    );
    assert_eq!(entry.text, expected_text);
    assert_eq!(entry.more.as_deref(), expected_more);
}

#[test]
fn shown_path_relativizes_cwd_and_home() {
    assert_eq!(
        shown_path("/work/app/src/lib.rs", Some("/work/app")),
        "src/lib.rs"
    );
    assert_eq!(shown_path("/etc/hosts", Some("/work/app")), "/etc/hosts");
    if let Some(home) = env::var_os("HOME")
        .and_then(|home| home.into_string().ok())
        .filter(|home| !home.is_empty() && !home.ends_with('/'))
    {
        assert_eq!(shown_path(&home, None), "~");
        assert_eq!(
            shown_path(&format!("{home}/docs/plan.md"), None),
            "~/docs/plan.md"
        );
        assert_eq!(
            shown_path(&format!("{home}-other/file.txt"), None),
            format!("{home}-other/file.txt")
        );
    }
}
