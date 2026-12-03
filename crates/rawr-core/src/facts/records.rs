//! Transcript JSONL record schemas and user-message / tool-result parsing.

use std::borrow::Cow;

use serde::Deserialize;
use serde_json::value::RawValue;

use super::stretch::Stretch;
use super::{EntryRole, Outcome};

/// How many characters of a tool's result the facts keep.
pub(super) const RESULT_CHARS: usize = 2000;

/// How many characters of an entry's text the facts keep.
pub(super) const TEXT_CHARS: usize = 4000;

/// The lead Claude Code writes before a message from another session.
const PEER_LEAD: &str = "Another Claude session sent a message";

/// The lead before a message relayed from a channel.
const RELAY_LEAD: &str = "A message arrived from ";

/// An entry's kind, the text it shows, and the longer text it opens to.
pub(super) type Shown = (EntryRole, String, Option<String>);

/// The fields of a transcript line the facts use; every other is skipped
/// without being built, and a message's content stays unparsed until the
/// line's kind needs it.
#[derive(Debug, Deserialize)]
pub(super) struct Record<'line> {
    #[serde(rename = "type", borrow, default)]
    pub(super) tag: Cow<'line, str>,
    #[serde(borrow, default)]
    pub(super) timestamp: Option<Cow<'line, str>>,
    #[serde(rename = "gitBranch", borrow, default)]
    pub(super) git_branch: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) cwd: Option<Cow<'line, str>>,
    #[serde(rename = "isMeta", default)]
    pub(super) is_meta: bool,
    #[serde(rename = "isSidechain", default)]
    pub(super) sidechain: bool,
    #[serde(rename = "isCompactSummary", default)]
    pub(super) summary: bool,
    #[serde(borrow, default)]
    pub(super) message: Option<Message<'line>>,
    #[serde(rename = "prRepository", default)]
    pub(super) pr_repository: Option<String>,
    #[serde(rename = "prNumber", default)]
    pub(super) pr_number: Option<u64>,
    #[serde(rename = "prUrl", default)]
    pub(super) pr_url: Option<String>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Message<'line> {
    #[serde(borrow, default)]
    pub(super) model: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) content: Option<&'line RawValue>,
    #[serde(default)]
    pub(super) usage: Option<Usage>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Usage {
    #[serde(default)]
    pub(super) output_tokens: u64,
}

/// One part of a message's content, as far as the facts look.
#[derive(Debug, Deserialize)]
pub(super) struct Part<'line> {
    #[serde(rename = "type", borrow, default)]
    pub(super) tag: Cow<'line, str>,
    #[serde(borrow, default)]
    pub(super) text: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) name: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) input: Option<&'line RawValue>,
    /// A tool call's ID, which its result names.
    #[serde(borrow, default)]
    pub(super) id: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) tool_use_id: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) content: Option<&'line RawValue>,
    #[serde(default)]
    pub(super) is_error: bool,
}

/// The fields of a tool call's input that the facts read; every tool
/// fills a few of them.
#[derive(Debug, Default, Deserialize)]
pub(super) struct Input<'line> {
    #[serde(borrow, default)]
    pub(super) subject: Option<Cow<'line, str>>,
    #[serde(rename = "taskId", default)]
    pub(super) task_id: Option<serde_json::Value>,
    #[serde(borrow, default)]
    pub(super) status: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) file_path: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) command: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) description: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) pattern: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) skill: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) todos: Option<Vec<Todo<'line>>>,
    #[serde(borrow, default)]
    pub(super) old_string: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) notebook_path: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) path: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) pages: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) url: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) query: Option<Cow<'line, str>>,
    #[serde(rename = "subagent_type", borrow, default)]
    pub(super) subagent: Option<Cow<'line, str>>,
    #[serde(borrow, default)]
    pub(super) to: Option<Cow<'line, str>>,
    #[serde(default)]
    pub(super) message: Option<serde_json::Value>,
    #[serde(borrow, default)]
    pub(super) prompt: Option<Cow<'line, str>>,
}

#[derive(Debug, Deserialize)]
pub(super) struct Todo<'line> {
    #[serde(borrow, default)]
    pub(super) content: Cow<'line, str>,
    #[serde(borrow, default)]
    pub(super) status: Cow<'line, str>,
}

/// What a user line shows, as Claude Code draws it: a prompt, a command,
/// a message the session was sent. Tool results, injected context and
/// the entries Claude Code draws nothing for give `None`.
pub(super) fn entry(content: &RawValue) -> Option<Shown> {
    let text = if let Ok(text) = serde_json::from_str::<Cow<'_, str>>(content.get()) {
        text.into_owned()
    } else {
        let parts = serde_json::from_str::<Vec<Part<'_>>>(content.get()).ok()?;
        if parts.iter().any(|part| part.tag == "tool_result") {
            return None;
        }
        parts
            .iter()
            .filter_map(|part| part.text.as_deref())
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (kind, shown, more) = said_as(text.trim())?;
    let shown = clean(&shown);
    (!shown.is_empty()).then(|| {
        (
            kind,
            shown,
            more.map(|more| clean(&more))
                .filter(|more| !more.is_empty()),
        )
    })
}

/// `text` with its line breaks, without control characters, cut to
/// `most` characters and ended with `…` when more was left.
fn cut(text: &str, most: usize) -> String {
    let mut chars = text.trim().chars().filter_map(|c| match c {
        '\t' => Some(' '),
        '\n' => Some('\n'),
        c if c.is_control() => None,
        c => Some(c),
    });
    let mut out: String = chars.by_ref().take(most).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

/// `text` cut to [`TEXT_CHARS`].
pub(super) fn clean(text: &str) -> String {
    cut(text, TEXT_CHARS)
}

/// Puts each tool result in `content` with its call, or keeps it for a
/// call an older stretch holds.
pub(super) fn results(stretch: &mut Stretch, content: &RawValue) {
    let Ok(parts) = serde_json::from_str::<Vec<Part<'_>>>(content.get()) else {
        return;
    };
    for part in parts.iter().filter(|part| part.tag == "tool_result") {
        let Some(call) = part.tool_use_id.as_deref() else {
            continue;
        };
        let text = part.content.map_or_default(result_text);
        let mut text = cut(&text, RESULT_CHARS);
        if text.is_empty() {
            "(No output)".clone_into(&mut text);
        }
        let outcome = Outcome {
            text,
            error: part.is_error,
        };
        match stretch
            .facts
            .activity
            .iter_mut()
            .rev()
            .find(|said| said.call.as_deref() == Some(call))
        {
            Some(said) => said.result = Some(outcome),
            None => stretch.results.push((call.to_owned(), outcome)),
        }
    }
}

/// A tool result's text: a string, or its text parts one after another,
/// a picture as `[Image]`.
fn result_text(content: &RawValue) -> String {
    if let Ok(text) = serde_json::from_str::<Cow<'_, str>>(content.get()) {
        return text.into_owned();
    }
    serde_json::from_str::<Vec<Part<'_>>>(content.get()).map_or_default(|parts| {
        parts
            .iter()
            .map(|part| match part.tag.as_ref() {
                "image" => "[Image]".to_owned(),
                _ => part.text.as_deref().unwrap_or_default().to_owned(),
            })
            .collect::<Vec<_>>()
            .join("\n")
    })
}

/// How Claude Code draws a user line's text, in its order of checks.
pub(super) fn said_as(text: &str) -> Option<Shown> {
    if text.is_empty() || text == "(no content)" {
        return None;
    }
    if text == "[Request interrupted by user]"
        || text == "[Request interrupted by user for tool use]"
    {
        return Some((EntryRole::Interrupted, "Interrupted".to_owned(), None));
    }
    // A message's own lead line comes before its tag.
    let body = if text.starts_with(PEER_LEAD) || text.starts_with(RELAY_LEAD) {
        text.split_once('\n')
            .map_or("", |(_, rest)| rest.trim_start())
    } else {
        text
    };
    if body.starts_with("<teammate-message ") {
        let from = attribute(body, "teammate_id")
            .unwrap_or("teammate")
            .to_owned();
        let inner = element(body, "teammate-message").unwrap_or_default();
        if inner.starts_with('{') {
            return teammate_note(from, inner);
        }
        return Some(match attribute(body, "summary") {
            Some(summary) => (
                EntryRole::Message { from },
                summary.to_owned(),
                Some(inner.to_owned()),
            ),
            None => (EntryRole::Message { from }, inner.to_owned(), None),
        });
    }
    if body.starts_with("<cross-session-message") {
        let from = attribute(body, "from-name")
            .or_else(|| {
                attribute(body, "from").map(|from| {
                    let name = from.rsplit('/').next().unwrap_or(from);
                    name.strip_suffix(".sock").unwrap_or(name)
                })
            })
            .unwrap_or("peer");
        let what = element(body, "cross-session-message").unwrap_or_default();
        return Some((
            EntryRole::Message {
                from: from.to_owned(),
            },
            what.to_owned(),
            None,
        ));
    }
    if body.starts_with(r#"<channel source=""#) {
        let source = attribute(body, "source").unwrap_or_default();
        let server = source.rsplit(':').next().unwrap_or(source);
        let from = attribute(body, "user")
            .map_or_else(|| server.to_owned(), |user| format!("{server} · {user}"));
        let what = element(body, "channel").unwrap_or_default();
        return Some((EntryRole::Relayed { from }, what.to_owned(), None));
    }
    if text.starts_with("<command-name>") || text.starts_with("<command-message>") {
        let name = element(text, "command-name")
            .or_else(|| element(text, "command-message"))?
            .trim_start_matches('/');
        if element(text, "skill-format").is_some() {
            return Some((EntryRole::Command, format!("Skill({name})"), None));
        }
        let args = element(text, "command-args").unwrap_or_default();
        return Some((EntryRole::Command, format!("/{name} {args}"), None));
    }
    if text.starts_with("<bash-input>") {
        return Some((
            EntryRole::Shell,
            element(text, "bash-input")?.to_owned(),
            None,
        ));
    }
    if text.contains("<user-memory-input>") {
        return Some((
            EntryRole::Memory,
            element(text, "user-memory-input")?.to_owned(),
            None,
        ));
    }
    if text.contains("<task-notification") {
        // A tool call's late result shows with the call, not here.
        if element(text, "task-type") == Some("tool_call") {
            return None;
        }
        let summary = element(text, "summary")?;
        let status = element(text, "status").unwrap_or_default().to_owned();
        return Some((EntryRole::Ended { status }, summary.to_owned(), None));
    }
    // Shell output, command output, ticks, caveats, wakes and the rest of
    // what Claude Code sends as a user line draw nothing here.
    if text.starts_with('<') {
        return None;
    }
    Some((EntryRole::Prompt, text.to_owned(), None))
}

/// One of the notes Claude Code's teammates send as JSON, as Claude Code
/// draws it; `None` for the ones it draws nothing for.
fn teammate_note(from: String, json: &str) -> Option<Shown> {
    let note: serde_json::Value = serde_json::from_str(json).ok()?;
    let field = |name: &str| {
        note.get(name)
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    };
    let kind = field("type").unwrap_or_default();
    Some(match kind.as_str() {
        "idle_notification" => {
            let how = match field("idleReason").as_deref() {
                Some("failed") => "failed",
                Some("interrupted") => "was interrupted",
                _ => "finished",
            };
            let result = field("result");
            let text = field("failureReason")
                .or_else(|| field("summary"))
                .or_else(|| {
                    result
                        .as_deref()
                        .and_then(|result| result.lines().next())
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            (
                EntryRole::Idle {
                    from,
                    how: how.to_owned(),
                },
                text,
                result,
            )
        }
        "task_completed" => {
            let id = note
                .get("taskId")
                .map_or_default(|id| id.as_str().map_or_else(|| id.to_string(), str::to_owned));
            let subject = field("taskSubject").map_or_default(|subject| format!(" ({subject})"));
            (
                EntryRole::Message { from },
                format!("Completed task #{id}{subject}"),
                None,
            )
        }
        "shutdown_approved" => return None,
        "shutdown_request" => (
            EntryRole::Message { from },
            format!(
                "Shutdown request{}",
                field("reason").map_or_default(|reason| format!(": {reason}"))
            ),
            None,
        ),
        "shutdown_rejected" => (
            EntryRole::Message { from },
            format!(
                "Shutdown rejected{}",
                field("reason").map_or_default(|reason| format!(": {reason}"))
            ),
            None,
        ),
        "plan_approval_request" => (
            EntryRole::Message { from },
            "Plan approval request".to_owned(),
            field("planContent"),
        ),
        "plan_approval_response" => {
            let approved = note
                .get("approved")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            (
                EntryRole::Message { from },
                if approved {
                    "✓ Plan approved"
                } else {
                    "✗ Plan rejected"
                }
                .to_owned(),
                field("feedback"),
            )
        }
        "task_assignment" => (
            EntryRole::Message { from },
            format!(
                "Task #{} assigned: {}",
                field("taskId").unwrap_or_default(),
                field("subject").unwrap_or_default()
            ),
            field("description"),
        ),
        _ => (
            EntryRole::Message { from },
            field("content")
                .or_else(|| field("summary"))
                .unwrap_or_else(|| json.to_owned()),
            None,
        ),
    })
}

/// The text inside the first `<name …>…</name>` of `text`.
fn element<'text>(text: &'text str, name: &str) -> Option<&'text str> {
    let open = format!("<{name}");
    let mut from = 0;
    let start = loop {
        let at = from + text.get(from..)?.find(&open)?;
        let after = at + open.len();
        match text.get(after..)?.chars().next() {
            Some('>' | ' ' | '\n' | '\t') => break after,
            _ => from = after,
        }
    };
    let inner = start + text.get(start..)?.find('>')? + 1;
    let end = inner + text.get(inner..)?.find(&format!("</{name}>"))?;
    Some(text.get(inner..end)?.trim())
}

/// The value of the first `name="…"` attribute in `text`.
fn attribute<'text>(text: &'text str, name: &str) -> Option<&'text str> {
    let key = format!(r#" {name}=""#);
    let start = text.find(&key)? + key.len();
    let end = start + text.get(start..)?.find('"')?;
    text.get(start..end)
}
