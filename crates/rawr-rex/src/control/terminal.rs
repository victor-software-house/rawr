//! Terminal size, process inspection, and synthetic input events over Rex.

use anyhow::Result;
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::{Value, json};

use crate::client::Client;

/// A terminal's size, from `com.superlogical.terminal.size`.
#[derive(Debug, Clone, Copy, Deserialize, serde::Serialize)]
pub struct Size {
    /// Width in terminal columns.
    pub columns: u32,
    /// Height in terminal rows.
    pub rows: u32,
    /// Width of one character cell in pixels.
    pub cell_width_px: u32,
    /// Height of one character cell in pixels.
    pub cell_height_px: u32,
}

/// The processes of a terminal, from `com.superlogical.terminal.process`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Processes {
    /// The process in the foreground: the shell at its prompt, or the
    /// command it runs.
    #[serde(default)]
    pub foreground: Option<Process>,
    /// The process the terminal started, usually a shell, or `login` above
    /// one.
    #[serde(default)]
    pub child: Option<Process>,
    /// The processes between `foreground` and `child`, nearest first and
    /// ending with `child`; absent when `foreground` is `child`.
    #[serde(default)]
    pub ancestors: Option<Vec<Process>>,
}

impl Processes {
    /// Whether `pid` (or its `foreground_group`, provided only when this
    /// process is in the foreground process group of its controlling terminal)
    /// belongs to this Rex pane's foreground process tree.
    ///
    /// A background job receives `foreground_group = None` and fails when its
    /// own PID is not foreground; an IDE or GUI terminal started from a Rex
    /// shell runs in a separate PTY with a distinct process group.
    #[must_use]
    pub fn owns_process(&self, pid: u32, foreground_group: Option<u32>) -> bool {
        self.foreground.as_ref().is_some_and(|proc| {
            proc.pid == pid || foreground_group.is_some_and(|group| proc.pid == group)
        }) || self.ancestors.iter().flatten().any(|proc| proc.pid == pid)
    }
}

/// One process of a terminal.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Process {
    /// OS process identifier.
    pub pid: u32,
    /// The file name of the executable, such as `zsh`.
    pub name: String,
    /// The script an interpreter such as `node` or a shell runs.
    #[serde(default)]
    pub script: Option<String>,
    /// The executable, with symlinks resolved; absent when Rex cannot read
    /// it.
    #[serde(default)]
    pub path: Option<String>,
}

/// A key rawr presses in a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    /// Ctrl-E: the end of the input line.
    CtrlE,
    /// Ctrl-U: delete the input line before the cursor.
    CtrlU,
    /// Enter / Return key.
    Enter,
}

impl Key {
    /// The key as `block.event` takes it: the physical key, its modifiers,
    /// and the code point it types without shift.
    fn payload(self) -> Value {
        let (key, mods, codepoint) = match self {
            Self::CtrlE => ("key_e", "ctrl", 'e'),
            Self::CtrlU => ("key_u", "ctrl", 'u'),
            Self::Enter => ("enter", "", '\r'),
        };
        json!({
            "key": key,
            "mods": mods,
            "consumed_mods": "",
            "text": "",
            "unshifted_codepoint": u32::from(codepoint),
            "composing": false,
            "action": "press",
        })
    }
}

/// An input event rawr sends to a pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input<'a> {
    /// Single synthetic key press.
    Key(Key),
    /// Text pasted as one piece.
    Paste(&'a str),
}

impl Client {
    /// The size of the terminal in `block_id`: its columns and rows, and
    /// the pixel size of one cell.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    pub fn terminal_size(&mut self, session_id: &str, block_id: &str) -> Result<Size> {
        self.call(
            "com.superlogical.terminal.size",
            &json!({ "session_id": session_id, "block_id": block_id, "args": {} }),
        )
    }

    /// The foreground process of the terminal `block_id` and the processes
    /// below it.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    pub fn processes(&mut self, session_id: &str, block_id: &str) -> Result<Processes> {
        self.call(
            "com.superlogical.terminal.process",
            &json!({ "session_id": session_id, "block_id": block_id, "args": {} }),
        )
    }

    /// Sends `input` straight to `block_id`, past any key binding.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    pub fn send_input(&mut self, session_id: &str, block_id: &str, input: Input<'_>) -> Result<()> {
        let event = match input {
            Input::Key(key) => json!({ "type": "key", "payload": key.payload() }),
            Input::Paste(text) => json!({ "type": "paste", "payload": { "text": text } }),
        };
        self.call::<_, IgnoredAny>(
            "block.event",
            &json!({ "session_id": session_id, "block_id": block_id, "event": event }),
        )?;
        Ok(())
    }
}
