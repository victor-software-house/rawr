//! `ctl-core` table and hyperlink formatting for `rawr` CLI output.

use ctl_core::{
    document::Link,
    prelude::{Document, Text, doc, text},
};
use rawr_core::{
    session,
    status::{Status, sessions::Recorded},
};
use rawr_daemon::{resume::all::Row as ResumeAllRow, suspend::Row as SuspendRow};
use rawr_rex::status::Row as StatusRow;

/// `path` as text that links to the file or folder it names, or as plain text
/// when it cannot be linked: a relative path, or one too long.
pub(crate) fn path_text(path: &str) -> Text {
    Link::file(path).map_or_else(|_| Text::plain(path), |link| text! { link(&link, path) })
}

/// `url` as text that links to itself, or as plain text when it is not a
/// link.
pub(crate) fn url_text(url: &str) -> Text {
    Link::new(url).map_or_else(|_| Text::plain(url), |link| text! { link(&link, url) })
}

/// Formats a pane's Claude status with its semantic role.
fn status_text(status: Status) -> Text {
    let word = status.word();
    text! {
        @match status {
            Status::NeedsPermission
            | Status::NeedsAnswer
            | Status::NeedsLogin
            | Status::NeedsInput => { warning(word) }
            Status::Failed => { error(word) }
            Status::Done => { metavar(word) }
            Status::Working => { success(word) }
            Status::Idle | Status::Stopped => { muted(word) }
        }
    }
}

/// Formats a session title, muting the placeholder for an untitled session.
pub(crate) fn title_text(title: &str) -> Text {
    text! {
        @if title == session::UNTITLED {
            muted(title)
        } else {
            plain(title)
        }
    }
}

/// The table of panes printed by `rawr status`.
pub(crate) fn status_document(rows: &[StatusRow]) -> Document {
    doc! {
        @if !rows.is_empty() {
            table {
                head { "Pane", "Title", "Folder", "Status" }
                @for row in rows {
                    row {
                        row.pane.as_str(),
                        title_text(&row.title),
                        path_text(&row.folder),
                        status_text(row.status),
                    }
                }
            }
        }
    }
}

/// The table of recorded sessions printed by `rawr status --sessions`.
pub(crate) fn sessions_document(sessions: &[Recorded]) -> Document {
    doc! {
        @if !sessions.is_empty() {
            table {
                head { "Session", "Block", "Transcript" }
                @for session in sessions {
                    row {
                        session.session.as_str(),
                        session.block.as_str(),
                        path_text(&session.transcript),
                    }
                }
            }
        }
    }
}

/// The table of pane outcomes printed by `rawr resume --all`.
pub(crate) fn resume_all_document(rows: &[ResumeAllRow]) -> Document {
    doc! {
        @if !rows.is_empty() {
            table {
                head { "Session", "Block", "Outcome", "Reason" }
                @for row in rows {
                    row {
                        row.session.as_deref().unwrap_or_default(),
                        row.block.as_str(),
                        row.outcome.word(),
                        row.reason.as_deref().unwrap_or_default(),
                    }
                }
            }
        }
    }
}

/// The table of pane outcomes printed by `rawr suspend --idle`.
pub(crate) fn suspend_document(rows: &[SuspendRow]) -> Document {
    doc! {
        @if !rows.is_empty() {
            table {
                head { "Session", "Block", "Idle", "Outcome", "Reason" }
                @for row in rows {
                    row {
                        row.session.as_str(),
                        row.block.as_str(),
                        row.idle_secs.map_or_else(String::new, format_idle_seconds),
                        row.outcome.word(),
                        row.reason.as_deref().unwrap_or_default(),
                    }
                }
            }
        }
    }
}

fn format_idle_seconds(secs: u64) -> String {
    match secs {
        86_400.. => format!("{}d", secs / 86_400),
        3600..86_400 => format!("{}h", secs / 3600),
        60..3600 => format!("{}m", secs / 60),
        0..60 => format!("{secs}s"),
    }
}

#[cfg(test)]
mod tests;
