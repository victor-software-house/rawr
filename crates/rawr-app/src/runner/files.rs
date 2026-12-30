//! File-open policy (`files` config) and platform opener invocation.

use std::{
    ffi::OsStr,
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    thread,
};

use rawr_core::config::{Files, Opening};

use crate::state::App;

/// Which setting decided how a file opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Rule {
    /// rawr could not read the file's metadata, or its extension is not
    /// valid UTF-8.
    Unreadable,
    /// The file is a folder or has an execute bit, under
    /// `files.reveal_runnable`.
    Runnable,
    /// The file has no extension, under `files.no_extension`.
    NoExtension,
    /// The file's extension, under `files.open`, `files.text` or
    /// `files.other`.
    Extension,
}

/// How a click opens `path`, a canonical path, under the `files` config,
/// and the setting that decided it. A file that rawr cannot read, or whose
/// extension is not valid UTF-8, opens in its folder.
pub(crate) fn opening(path: &Path, files: &Files) -> (Opening, Rule) {
    match fs::metadata(path) {
        Err(_) => (Opening::Reveal, Rule::Unreadable),
        Ok(meta)
            if files.reveal_runnable
                && (meta.is_dir() || meta.permissions().mode() & 0o111 != 0) =>
        {
            (Opening::Reveal, Rule::Runnable)
        }
        Ok(_) => match path.extension().map(OsStr::to_str) {
            None => (files.opening_for(None), Rule::NoExtension),
            Some(Some(extension)) => (files.opening_for(Some(extension)), Rule::Extension),
            Some(None) => (Opening::Reveal, Rule::Unreadable),
        },
    }
}

/// Why a file opened in its folder, and the setting that changes it.
pub(crate) fn reveal_reason(rule: Rule, configured: Opening) -> &'static str {
    if configured == Opening::Text {
        return "this system cannot open a file as text";
    }
    match rule {
        Rule::Unreadable => "rawr could not read its metadata or extension",
        Rule::Runnable => {
            "it is a folder or has an execute bit; set files.reveal_runnable to false in config.yaml to open it"
        }
        Rule::NoExtension => {
            "set files.no_extension in config.yaml to open files with no extension"
        }
        Rule::Extension => {
            "add its extension to files.open or files.text in config.yaml to open it"
        }
    }
}

/// The command that opens `path`, a canonical path, with `how`: `open` on
/// macOS, with `-t` for text and `-R` to reveal, and `xdg-open` elsewhere,
/// which reveals a file by opening its folder. Its output goes nowhere,
/// so it never lands on the drawn screen. A session could still swap the
/// file between the check and the open; the canonical path narrows that to
/// the moment between the two.
fn opener(path: &Path, how: Opening) -> Command {
    let mut command = if cfg!(target_os = "macos") {
        let mut command = Command::new("/usr/bin/open");
        match how {
            Opening::Open => {}
            Opening::Text => {
                command.arg("-t");
            }
            Opening::Reveal => {
                command.arg("-R");
            }
        }
        command.arg(path);
        command
    } else {
        let mut command = Command::new("xdg-open");
        command.arg(match how {
            Opening::Open => path,
            // xdg-open has no text mode: it would start the handler for the
            // file type.
            Opening::Text | Opening::Reveal => path.parent().unwrap_or(path),
        });
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    command
}

/// Opens `file` with the opening [`opening`] returns, so by default a click
/// never runs a file a session wrote. When the file is gone, the search box
/// shows a notice.
pub(crate) fn open_file(file: &Path, files: &Files, app: &mut App) {
    let Ok(path) = fs::canonicalize(file) else {
        app.notice = Some(format!("{} is gone", file.display()));
        return;
    };
    let (configured, rule) = opening(&path, files);
    let how = match configured {
        // Only macOS can open a file of any type as text.
        Opening::Text if !cfg!(target_os = "macos") => Opening::Reveal,
        how @ (Opening::Open | Opening::Text | Opening::Reveal) => how,
    };
    match opener(&path, how).spawn() {
        Ok(mut child) => {
            // The opener ends at once; its exit is collected off the loop.
            thread::spawn(move || child.wait());
            if how == Opening::Reveal {
                app.notice = Some(format!(
                    "Opened the folder of {}: {}",
                    file.display(),
                    reveal_reason(rule, configured)
                ));
            }
        }
        Err(error) => app.notice = Some(format!("could not open {}: {error}", file.display())),
    }
}
