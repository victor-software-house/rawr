//! `ctl-core` table and hyperlink formatting for `rawr` CLI output.

use ctl_core::document::{Link, Role, Text};
use ctl_core::prelude::Table;
use rawr_core::session;
use rawr_core::status::Status;
use rawr_core::status::sessions::Recorded;
use rawr_daemon::resume::all::Row as ResumeAllRow;
use rawr_daemon::suspend::Row as SuspendRow;
use rawr_rex::status::Row as StatusRow;

/// `path` as text that links to the file or folder it names, or as plain text
/// when it cannot be linked: a relative path, or one too long.
pub(crate) fn path_text(path: &str) -> Text {
    Text::new()
        .file_link(Role::Plain, path, path)
        .unwrap_or_else(|_| Text::plain(path))
}

/// `url` as text that links to itself, or as plain text when it is not a
/// link.
pub(crate) fn url_text(url: &str) -> Text {
    Link::new(url).map_or_else(
        |_| Text::plain(url),
        |link| Text::new().link(Role::Plain, url, link),
    )
}

const fn status_role(status: Status) -> Role {
    match status {
        Status::NeedsPermission | Status::NeedsAnswer | Status::NeedsLogin | Status::NeedsInput => {
            Role::Warning
        }
        Status::Failed => Role::Error,
        Status::Done => Role::Metavar,
        Status::Working => Role::Success,
        Status::Idle | Status::Stopped => Role::Muted,
    }
}

/// Formats a session title, muting the placeholder for an untitled session.
pub(crate) fn title_text(title: &str) -> Text {
    if title == session::UNTITLED {
        Text::new().muted(title)
    } else {
        Text::plain(title)
    }
}

pub(crate) fn status_cells(row: &StatusRow) -> [Text; 4] {
    [
        Text::plain(row.pane.as_str()),
        title_text(&row.title),
        path_text(&row.folder),
        Text::new().span(status_role(row.status), row.status.word()),
    ]
}

/// The table of panes printed by `rawr status`.
pub(crate) fn status_table(rows: &[StatusRow]) -> Table {
    rows.iter().fold(
        Table::new(["Pane", "Title", "Folder", "Status"]),
        |table, row| table.row(status_cells(row)),
    )
}

/// The table of recorded sessions printed by `rawr status --sessions`.
pub(crate) fn sessions_table(sessions: &[Recorded]) -> Table {
    sessions.iter().fold(
        Table::new(["Session", "Block", "Transcript"]),
        |table, session| {
            table.row([
                Text::plain(session.session.as_str()),
                Text::plain(session.block.as_str()),
                path_text(&session.transcript),
            ])
        },
    )
}

/// The table of pane outcomes printed by `rawr resume --all`.
pub(crate) fn resume_all_table(rows: &[ResumeAllRow]) -> Table {
    rows.iter().fold(
        Table::new(["Session", "Block", "Outcome", "Reason"]),
        |table, row| {
            table.row([
                Text::plain(row.session.as_deref().unwrap_or_default()),
                Text::plain(row.block.as_str()),
                Text::plain(row.outcome.word()),
                Text::plain(row.reason.as_deref().unwrap_or_default()),
            ])
        },
    )
}

/// The table of pane outcomes printed by `rawr suspend --idle`.
pub(crate) fn suspend_table(rows: &[SuspendRow]) -> Table {
    rows.iter().fold(
        Table::new(["Session", "Block", "Idle", "Outcome", "Reason"]),
        |table, row| {
            let idle = row.idle_secs.map_or_else(String::new, format_idle_seconds);
            table.row([
                Text::plain(row.session.as_str()),
                Text::plain(row.block.as_str()),
                Text::plain(idle),
                Text::plain(row.outcome.word()),
                Text::plain(row.reason.as_deref().unwrap_or_default()),
            ])
        },
    )
}

fn format_idle_seconds(secs: u64) -> String {
    if secs >= 86_400 {
        format!("{}d", secs / 86_400)
    } else if secs >= 3600 {
        format!("{}h", secs / 3600)
    } else if secs >= 60 {
        format!("{}m", secs / 60)
    } else {
        format!("{secs}s")
    }
}

#[cfg(test)]
mod tests;
