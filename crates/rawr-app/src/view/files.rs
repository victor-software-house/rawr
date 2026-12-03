//! Files tab chips, changed/read file lists, and shortened folder paths.

use std::env;
use std::hash::{DefaultHasher, Hash, Hasher};

use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use rawr_core::facts::Facts;

use super::ScratchFiles;
use super::format::Rows;
use crate::state::{self, App, Focus, Target};
use crate::{markup, theme};

/// A file list's rows, each with its place in the full list.
type Listed<'files> = Vec<(usize, &'files (String, usize))>;

/// The files the session changed, then under `Read` the ones it only
/// read, each list the most used first: each file's name, then its folder
/// shortened to fit, dim. A row of chips above narrows the lists to the
/// changed or the read files and to one file type; a click on a file
/// opens it, and on its folder narrows the tab to that folder.
#[expect(
    clippy::too_many_lines,
    reason = "draws the files tab's chips and both file lists in one pass"
)]
pub(super) fn files(
    lines: &mut Vec<Line<'static>>,
    rows: &mut Rows,
    app: &App,
    facts: &Facts,
    cwd: &str,
    width: usize,
) {
    let filter = app.filter(Focus::Session);
    let changed = facts.files.len();
    // A file the session changed shows once, with the changes.
    let read: Vec<_> = facts
        .read
        .iter()
        .enumerate()
        .filter(|(_, (path, _))| !facts.files.iter().any(|(file, _)| file == path))
        .map(|(index, file)| (changed + index, file))
        .collect();
    // Files in temporary folders, such as a session's scratch logs, stay
    // out unless asked for, as scratch sessions do.
    let scratch_files = if app.show_scratch_files {
        ScratchFiles::Show
    } else {
        ScratchFiles::Hide
    };
    let kept = |list| scratch_split(list, filter, scratch_files);
    let (changed_list, changed_scratch) = kept(facts.files.iter().enumerate().collect());
    let (read_list, read_scratch) = kept(read);
    let scratch = changed_scratch + read_scratch;
    // The chips: which list, then the file types the lists hold, the most
    // common first.
    let mut types: Vec<(String, usize)> = Vec::new();
    for (_, (path, _)) in changed_list
        .iter()
        .filter(|_| app.files_shown != state::Shown::Read)
        .chain(
            read_list
                .iter()
                .filter(|_| app.files_shown != state::Shown::Changed),
        )
    {
        let kind = file_extension(path);
        match types.iter_mut().find(|(known, _)| *known == kind) {
            Some((_, count)) => *count += 1,
            None => types.push((kind, 1)),
        }
    }
    types.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    let chosen = app.file_extension;
    let mut chips: Vec<(String, Target, bool)> = vec![
        (
            format!(" All {} ", changed_list.len() + read_list.len()),
            Target::FileScope(state::Shown::All),
            app.files_shown == state::Shown::All,
        ),
        (
            format!(" Changed {} ", changed_list.len()),
            Target::FileScope(state::Shown::Changed),
            app.files_shown == state::Shown::Changed,
        ),
        (
            format!(" Read {} ", read_list.len()),
            Target::FileScope(state::Shown::Read),
            app.files_shown == state::Shown::Read,
        ),
    ];
    for (kind, count) in types.iter().take(8) {
        let key = type_key(kind);
        chips.push((
            format!(" {kind} {count} "),
            Target::FileExtension(key),
            chosen == Some(key),
        ));
    }
    let mut spans = Vec::new();
    let mut x = 0;
    for (index, (text, target, on)) in chips.into_iter().enumerate() {
        let gap = if index == 3 { "   " } else { " " };
        if index > 0 {
            spans.push(Span::raw(gap));
            x += gap.len();
        }
        let size = text.chars().count();
        if x + size > width {
            break;
        }
        let hovered = app.hover == Some(target);
        let style = if on {
            theme::raised()
                .fg(theme::ACCENT)
                .add_modifier(Modifier::BOLD)
        } else if hovered {
            theme::hover()
        } else {
            theme::dim()
        };
        rows.push((lines.len(), Some((x, x + size)), target));
        spans.push(Span::styled(text, style));
        x += size;
    }
    lines.push(Line::from(spans));
    lines.push(Line::default());
    let lists = [
        (None, changed_list, app.files_shown != state::Shown::Read),
        (
            Some("Read"),
            read_list,
            app.files_shown != state::Shown::Changed,
        ),
    ];
    for (title, mut list, shown) in lists {
        if !shown {
            continue;
        }
        if let Some(key) = chosen {
            list.retain(|(_, (path, _))| type_key(&file_extension(path)) == key);
        }
        if list.is_empty() {
            continue;
        }
        if let Some(title) = title
            && app.files_shown == state::Shown::All
        {
            if lines.len() > 2 {
                lines.push(Line::default());
            }
            lines.push(Line::from(vec![
                Span::styled(title, theme::header()),
                Span::styled(format!("  {}", list.len()), theme::dim()),
            ]));
        }
        list.sort_by(|(_, a), (_, b)| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        for (index, (path, count)) in list {
            let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
            let count = format!("{count:>4}× ");
            let room = width.saturating_sub(count.chars().count() + name.chars().count() + 2);
            let shown_folder = short_folder(folder, cwd, room);
            let hovered = app.hover == Some(Target::File(index));
            let on_folder = app.hover == Some(Target::Folder(index));
            let start = count.chars().count() + name.chars().count() + 2;
            let end = start + shown_folder.chars().count();
            let line = Line::from(vec![
                Span::styled(count, theme::dim()),
                Span::styled(
                    name.to_owned(),
                    if hovered {
                        Style::new()
                            .fg(theme::ACCENT)
                            .add_modifier(Modifier::BOLD | Modifier::UNDERLINED)
                    } else {
                        Style::new().add_modifier(Modifier::BOLD)
                    },
                ),
                Span::raw("  "),
                Span::styled(
                    shown_folder,
                    if on_folder {
                        Style::new()
                            .fg(theme::ACCENT)
                            .add_modifier(Modifier::UNDERLINED)
                    } else {
                        theme::dim()
                    },
                ),
            ]);
            rows.push((lines.len(), Some((start, end)), Target::Folder(index)));
            rows.push((lines.len(), Some((0, start)), Target::File(index)));
            lines.push(markup::fit(&line, width));
        }
    }
    if scratch > 0 {
        let hovered = app.hover == Some(Target::ScratchFiles);
        let text = if app.show_scratch_files {
            format!("  − hide {scratch} files in temporary folders")
        } else {
            format!("  + {scratch} files in temporary folders")
        };
        lines.push(Line::default());
        rows.push((lines.len(), None, Target::ScratchFiles));
        lines.push(Line::styled(
            text,
            if hovered {
                Style::new().fg(theme::ACCENT)
            } else {
                theme::dim()
            },
        ));
    }
}

/// The files of `list` that pass `filter`, without the ones in temporary
/// folders unless `scratch` asks for them, and how many are in those.
fn scratch_split<'files>(
    list: Listed<'files>,
    filter: &str,
    scratch: ScratchFiles,
) -> (Listed<'files>, usize) {
    let list: Vec<_> = list
        .into_iter()
        .filter(|(_, (path, _))| state::passes(filter, path))
        .collect();
    let temporary = list
        .iter()
        .filter(|(_, (path, _))| state::in_temp(path))
        .count();
    let list = list
        .into_iter()
        .filter(|(_, (path, _))| scratch == ScratchFiles::Show || !state::in_temp(path))
        .collect();
    (list, temporary)
}

/// A file's type as the chips name it: its extension with the dot, or its
/// whole name when it has none, such as `Makefile`.
fn file_extension(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() && !extension.is_empty() => {
            format!(".{}", extension.to_lowercase())
        }
        _ => name.to_owned(),
    }
}

/// The key a file type's chip is chosen by.
fn type_key(kind: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    kind.hash(&mut hasher);
    hasher.finish()
}

/// `folder` in at most `room` columns: inside the session's folder from
/// there, under the home folder from `~`; then its middle folders cut to
/// their first letter, from the left, and last its start dropped.
fn short_folder(folder: &str, cwd: &str, room: usize) -> String {
    let home = env::var("HOME").unwrap_or_default();
    let shown = if folder == cwd {
        ".".to_owned()
    } else if let Some(inside) = folder
        .strip_prefix(cwd)
        .and_then(|rest| rest.strip_prefix('/'))
        && !cwd.is_empty()
    {
        inside.to_owned()
    } else if !home.is_empty()
        && let Some(rest) = folder.strip_prefix(&home)
        && (rest.is_empty() || rest.starts_with('/'))
    {
        format!("~{rest}")
    } else {
        folder.to_owned()
    };
    let mut parts: Vec<String> = shown.split('/').map(str::to_owned).collect();
    let fits = |parts: &[String]| parts.join("/").chars().count() <= room;
    // The last folder says the most; the ones before it shrink first.
    let keep = parts.len().saturating_sub(1);
    for index in 0..keep {
        if fits(&parts) {
            break;
        }
        let Some(part) = parts.get_mut(index) else {
            break;
        };
        let short: String = part.strip_prefix('.').map_or_else(
            || part.chars().next().map_or_default(String::from),
            |rest| format!(".{}", rest.chars().next().map_or_default(String::from)),
        );
        *part = short;
    }
    let mut shown = parts.join("/");
    let size = shown.chars().count();
    if size > room {
        let cut = size - room.saturating_sub(1);
        shown = format!("…{}", shown.chars().skip(cut).collect::<String>());
    }
    shown
}
