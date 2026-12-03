//! Tool-call extraction and Claude Code activity row formatting.

use std::borrow::Cow;
use std::env;
use std::fmt::Write as _;

use serde_json::value::RawValue;

use super::records::{Input, Part, clean};
use super::stretch::{Place, Stretch, TaskOp, keep, touch};
use super::{EntryRole, Said, Task};
use crate::shell;

/// A tool's shown name, the text in its brackets, and what it opens to.
type Shown3 = (String, String, Option<String>);

/// What one tool call adds: its line in the activity, a task change, a sub-
/// agent, or a file it changed.
pub(super) fn call(
    stretch: &mut Stretch,
    at: Option<&str>,
    cwd: Option<&str>,
    part: &Part<'_>,
    place: &mut Place,
) {
    let name = part.name.as_deref().unwrap_or("tool");
    let input = part
        .input
        .and_then(|input| serde_json::from_str::<Input<'_>>(input.get()).ok())
        .unwrap_or_default();
    let facts = &mut stretch.facts;
    match name {
        "Agent" | "Task" => facts.agents += 1,
        "TaskCreate" => stretch.ops.push(TaskOp::Create(
            input.subject.as_deref().unwrap_or_default().to_owned(),
        )),
        "TaskUpdate" => stretch.ops.push(TaskOp::Update {
            id: match &input.task_id {
                Some(serde_json::Value::String(id)) => id.clone(),
                Some(serde_json::Value::Number(id)) => id.to_string(),
                _ => String::new(),
            },
            status: input.status.as_deref().map(str::to_owned),
            subject: input.subject.as_deref().map(str::to_owned),
        }),
        "TodoWrite" => {
            if let Some(todos) = &input.todos {
                stretch.ops.push(TaskOp::List(
                    todos
                        .iter()
                        .enumerate()
                        .map(|(index, todo)| Task {
                            id: (index + 1).to_string(),
                            subject: todo.content.as_ref().to_owned(),
                            status: todo.status.as_ref().to_owned(),
                        })
                        .collect(),
                ));
            }
        }
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            if let Some(path) = input
                .file_path
                .as_deref()
                .or(input.notebook_path.as_deref())
            {
                touch(&mut facts.files, path, 1);
            }
        }
        "Read" => {
            if let Some(path) = input.file_path.as_deref() {
                touch(&mut facts.read, path, 1);
            }
        }
        // What a shell command plainly writes counts as changed.
        "Bash" => {
            for path in shell::writes(input.command.as_deref().unwrap_or_default(), cwd) {
                touch(&mut facts.files, &path, 1);
            }
        }
        _ => {}
    }
    if let Some((shown, what, more)) = tool_line(name, &input, part.input, cwd) {
        keep(
            &mut facts.activity,
            &mut facts.activity_total,
            Said {
                id: place.take(),
                at: at.map(str::to_owned),
                text: clean(&what),
                role: EntryRole::Tool { name: shown },
                more: more
                    .map(|more| clean(&more))
                    .filter(|more| !more.is_empty()),
                call: part.id.as_deref().map(str::to_owned),
                result: None,
            },
        );
    }
}

/// The name Claude Code shows for a tool call and what it writes in the
/// brackets after it; `None` for the calls it draws no row for, such as
/// the task list's.
fn tool_line(
    name: &str,
    input: &Input<'_>,
    raw: Option<&RawValue>,
    cwd: Option<&str>,
) -> Option<Shown3> {
    let path = |path: Option<&Cow<'_, str>>| path.map_or_default(|path| shown_path(path, cwd));
    let (shown, what) = match name {
        "TodoWrite" | "TaskCreate" | "TaskUpdate" | "TaskList" | "TaskGet" => return None,
        "Bash" | "PowerShell" => (
            name.to_owned(),
            input.command.as_deref().unwrap_or_default().to_owned(),
        ),
        "Read" => {
            let mut what = path(input.file_path.as_ref());
            if let Some(pages) = input.pages.as_deref() {
                let _ = write!(what, " · pages {pages}");
            }
            ("Read".to_owned(), what)
        }
        "Edit" | "MultiEdit" => {
            let created = input.old_string.as_deref() == Some("");
            let shown = if created { "Create" } else { "Update" };
            (shown.to_owned(), path(input.file_path.as_ref()))
        }
        "Write" => ("Write".to_owned(), path(input.file_path.as_ref())),
        "NotebookEdit" => (
            "Edit Notebook".to_owned(),
            path(input.notebook_path.as_ref()),
        ),
        "Grep" | "Glob" => {
            let mut what = format!(
                r#"pattern: "{}""#,
                input.pattern.as_deref().unwrap_or_default()
            );
            if let Some(dir) = input.path.as_ref() {
                let _ = write!(what, r#", path: "{}""#, shown_path(dir, cwd));
            }
            ("Search".to_owned(), what)
        }
        "Agent" | "Task" => {
            let shown = match input.subagent.as_deref() {
                None | Some("" | "general-purpose") => "Agent",
                Some(kind) => kind,
            };
            return Some((
                shown.to_owned(),
                input.description.as_deref().unwrap_or_default().to_owned(),
                input.prompt.as_deref().map(str::to_owned),
            ));
        }
        "WebFetch" => (
            "Fetch".to_owned(),
            input.url.as_deref().unwrap_or_default().to_owned(),
        ),
        "WebSearch" => (
            "Web Search".to_owned(),
            format!(r#""{}""#, input.query.as_deref().unwrap_or_default()),
        ),
        "Skill" => (
            "Skill".to_owned(),
            input
                .skill
                .as_deref()
                .unwrap_or_default()
                .trim_start_matches('/')
                .to_owned(),
        ),
        "SendMessage" => {
            let message = match &input.message {
                Some(serde_json::Value::String(text)) => text.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            let to = input.to.as_deref().unwrap_or_default();
            return Some(("SendMessage".to_owned(), to.to_owned(), Some(message)));
        }
        _ => match name
            .strip_prefix("mcp__")
            .and_then(|rest| rest.split_once("__"))
        {
            Some((server, tool)) => (format!("{server} - {tool} (MCP)"), fields(raw)),
            None => (
                name.to_owned(),
                input
                    .description
                    .as_deref()
                    .map_or_else(|| fields(raw), str::to_owned),
            ),
        },
    };
    Some((shown, what, None))
}

/// A tool's input as Claude Code writes it for a tool with no row of its
/// own: `key: value` pairs, the values as JSON.
fn fields(raw: Option<&RawValue>) -> String {
    raw.and_then(|raw| {
        serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(raw.get()).ok()
    })
    .map_or_default(|map| {
        map.iter()
            .map(|(key, value)| format!("{key}: {value}"))
            .collect::<Vec<_>>()
            .join(", ")
    })
}

/// `path` as Claude Code shows it: inside the session's folder relative to
/// it, under the home folder from `~`, otherwise whole.
fn shown_path(path: &str, cwd: Option<&str>) -> String {
    if let Some(inside) = cwd
        .and_then(|cwd| path.strip_prefix(cwd))
        .and_then(|rest| rest.strip_prefix('/'))
        .filter(|rest| !rest.is_empty())
    {
        return inside.to_owned();
    }
    if let Some(home) = env::var_os("HOME").and_then(|home| home.into_string().ok())
        && let Some(rest) = path.strip_prefix(&home)
        && (rest.is_empty() || rest.starts_with('/'))
    {
        return format!("~{rest}");
    }
    path.to_owned()
}
