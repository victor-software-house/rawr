//! Every colour the app uses, by role. Text roles are ANSI slots, so the
//! terminal's own palette shows through; the two surface greys sit just
//! above a dark background.

use ratatui::style::{Color, Modifier, Style};
use rawr_core::status::Status;

pub(crate) const ACCENT: Color = Color::LightBlue;
pub(crate) const WARNING: Color = Color::Yellow;
pub(crate) const ERROR: Color = Color::Red;
pub(crate) const WORKING: Color = Color::Green;
/// The mark before a shell command the user ran.
pub(crate) const SHELL: Color = Color::Magenta;
/// The text of a tab's entries: a warm grey, so long transcripts do not
/// glare in the terminal's white.
pub(crate) const TEXT: Color = Color::Rgb(0xb8, 0xb3, 0xaa);
/// What an entry says around its text, such as a task's end.
pub(crate) const QUIET: Color = Color::Rgb(0x78, 0x75, 0x70);
/// The row under the pointer: one step above the background.
const HOVER: Color = Color::Indexed(234);
/// The selected row: two steps above the background.
const RAISED: Color = Color::Indexed(236);
/// Rules and borders.
const LINE: Color = Color::Indexed(238);

pub(crate) fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

pub(crate) fn line() -> Style {
    Style::new().fg(LINE)
}

/// A scrollbar's thumb while it fades out, from the first step to the last,
/// each a step nearer a dark background than the one before and than `LINE`.
const FADING: [Color; 4] = [
    Color::Indexed(237),
    Color::Indexed(236),
    Color::Indexed(235),
    Color::Indexed(234),
];

/// A scrollbar's thumb at fade `step`, counted from 1.
pub(crate) fn fading(step: u8) -> Style {
    let [first, second, third, last] = FADING;
    let color = match step {
        0 | 1 => first,
        2 => second,
        3 => third,
        _ => last,
    };
    Style::new().fg(color)
}

/// A scrollbar's thumb under the pointer or held: a step brighter than rest.
pub(crate) fn lit() -> Style {
    Style::new().fg(Color::Indexed(240))
}

/// A section header in the sidebar, such as `Needs you`.
pub(crate) fn header() -> Style {
    Style::new().add_modifier(Modifier::DIM | Modifier::BOLD)
}

pub(crate) fn hover() -> Style {
    Style::new().bg(HOVER)
}

pub(crate) fn raised() -> Style {
    Style::new().bg(RAISED)
}

/// Visual highlight state of a list row.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum RowTone {
    Plain,
    Hovered,
    Selected,
}

/// The background of a row: raised when selected, a step up when hovered.
pub(crate) fn row(tone: RowTone) -> Style {
    match tone {
        RowTone::Selected => raised(),
        RowTone::Hovered => hover(),
        RowTone::Plain => Style::new(),
    }
}

/// Visual highlight state of a tab, breadcrumb, or filter chip.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum ChipTone {
    Active,
    Hovered,
    Plain,
}

/// Style for a tab, breadcrumb, or filter chip.
pub(crate) fn chip(tone: ChipTone) -> Style {
    match tone {
        ChipTone::Active => raised().fg(ACCENT).add_modifier(Modifier::BOLD),
        ChipTone::Hovered => hover(),
        ChipTone::Plain => dim(),
    }
}

/// The braille spinner for the working state, one frame per tick.
const SPINNER: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

pub(crate) fn glyph(status: Status, frame: usize) -> &'static str {
    match status {
        Status::NeedsPermission | Status::NeedsInput | Status::NeedsAnswer => "?",
        Status::NeedsLogin => "!",
        Status::Failed => "✘",
        Status::Done => "✔",
        Status::Working => SPINNER.get(frame % SPINNER.len()).copied().unwrap_or("⠋"),
        Status::Idle => "○",
        Status::Stopped => "·",
    }
}

pub(crate) fn status(status: Status) -> Style {
    match status {
        Status::NeedsPermission | Status::NeedsAnswer | Status::NeedsLogin | Status::NeedsInput => {
            Style::new().fg(WARNING).add_modifier(Modifier::BOLD)
        }
        Status::Failed => Style::new().fg(ERROR),
        Status::Done => Style::new().fg(ACCENT),
        Status::Working => Style::new().fg(WORKING),
        Status::Idle | Status::Stopped => dim(),
    }
}

/// The section a status sits under in the sidebar.
pub(crate) const fn section(status: Status) -> &'static str {
    match status {
        Status::NeedsPermission | Status::NeedsAnswer | Status::NeedsLogin | Status::NeedsInput => {
            "Needs you"
        }
        Status::Failed => "Failed",
        Status::Done => "Done",
        Status::Working => "Working",
        Status::Idle => "Idle",
        Status::Stopped => "Stopped",
    }
}
