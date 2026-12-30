//! A list's scrollbar: where its thumb stands, what a press on it does, and
//! when it shows. It shows while its list scrolls, while the pointer is on
//! it and while its thumb is held; once none of these holds it stays for
//! [`HOLD`], fades out in [`STEPS`] steps over [`FADE`], and leaves its
//! column blank.
//!
//! The thumb's size is the share of the list in view, at least one row. It
//! touches an end of the track only when the view is at that end, so a thumb
//! at the top always means the first line.

use std::time::{Duration, Instant};

use ratatui::{buffer::Buffer, layout::Rect};

use crate::{state::Focus, theme};

/// How long the bar stays in full once nothing holds it.
pub(crate) const HOLD: Duration = Duration::from_millis(800);

/// How long the bar takes to fade out after [`HOLD`].
pub(crate) const FADE: Duration = Duration::from_millis(200);

/// How many steps of dimmer colour the fade takes.
pub(crate) const STEPS: u8 = 4;

/// Where a list stands, in lines: the first line in view, how many lines the
/// view holds, which is also the track's height, and how many the list has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Geometry {
    pub(crate) offset: u32,
    pub(crate) visible: u32,
    pub(crate) total: u32,
}

impl Geometry {
    pub(crate) fn new(offset: usize, visible: u16, total: usize) -> Self {
        let line = |lines: usize| u32::try_from(lines).unwrap_or(u32::MAX);
        Self {
            offset: line(offset),
            visible: u32::from(visible),
            total: line(total),
        }
    }

    /// Whether the list does not fit, so a bar is drawn.
    pub(crate) const fn shown(&self) -> bool {
        self.total > self.visible && self.visible > 0
    }

    /// Whether the track has the rows to draw a thumb in: one row is the
    /// thumb's own size, and leaves it nowhere to stand.
    const fn has_room(&self) -> bool {
        self.shown() && self.visible > 1
    }

    /// The thumb's size, once the track has room for one.
    fn size(&self) -> u64 {
        let (visible, total) = (u64::from(self.visible), u64::from(self.total));
        // Integer rounding of a share of the track, halves up.
        ((2 * visible * visible + total) / (2 * total)).clamp(1, visible.saturating_sub(1).max(1))
    }

    /// The thumb's first row in the track and its size, or `(0, 0)` for none:
    /// a track of one row has no thumb, and a track with one row of room has
    /// none while the view is between its ends, since the thumb there would
    /// touch an end.
    pub(crate) fn thumb(&self) -> (u32, u32) {
        if !self.has_room() {
            return (0, 0);
        }
        let (visible, total) = (u64::from(self.visible), u64::from(self.total));
        let size = self.size();
        let room = visible - size;
        let scrollable = total - visible;
        let offset = u64::from(self.offset);
        let top = if offset == 0 {
            0
        } else if offset >= scrollable {
            room
        } else {
            // Only the ends of the view touch the ends of the track.
            if room < 2 {
                return (0, 0);
            }
            ((2 * offset * room + scrollable) / (2 * scrollable)).clamp(1, room - 1)
        };
        (
            u32::try_from(top).unwrap_or(u32::MAX),
            u32::try_from(size).unwrap_or(u32::MAX),
        )
    }

    /// The first line in view for a thumb whose first row is `top`, which may
    /// lie outside the track: the inverse of [`Geometry::thumb`].
    pub(crate) fn offset_for_top(&self, top: i64) -> u32 {
        if !self.has_room() || top <= 0 {
            return 0;
        }
        let room = i64::from(self.visible) - i64::try_from(self.size()).unwrap_or(0);
        let scrollable = i64::from(self.total - self.visible);
        let line = |lines: i64| u32::try_from(lines).unwrap_or(u32::MAX);
        if room == 0 {
            0
        } else if top >= room {
            line(scrollable)
        } else {
            let offset = (2 * top * scrollable + room) / (2 * room);
            line(if scrollable < 2 { offset } else { offset.clamp(1, scrollable - 1) })
        }
    }
}

/// A list's scrollbar column as a frame drew it, with the geometry it drew
/// the thumb for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Track {
    pub(crate) list: Focus,
    /// The column, one cell wide and as tall as the list.
    pub(crate) area: Rect,
    pub(crate) geometry: Geometry,
}

/// Where a press on the bar landed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Press {
    /// On the thumb, `grab` rows below its top.
    Thumb { grab: u32 },
    /// On the track, above the thumb or below it.
    Track { above: bool },
}

/// Where a press on row `row` of the track lands, against the thumb as drawn,
/// `(top, size)`.
pub(crate) const fn press((top, size): (u32, u32), row: u32) -> Press {
    if row >= top && row < top + size {
        Press::Thumb { grab: row - top }
    } else {
        Press::Track { above: row < top }
    }
}

/// How the bar draws at a moment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Shade {
    /// Nothing: the column is blank.
    Hidden,
    /// The thumb at rest.
    Rest,
    /// The thumb fading out, from step 1 to step [`STEPS`].
    Fading(u8),
    /// The thumb under the pointer or held.
    Lit,
}

/// When a list's scrollbar was last in use.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Fade {
    used: Option<Instant>,
}

/// Whether the pointer is on a scrollbar or holds its thumb.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Highlight {
    Lit,
    Unlit,
}

impl Fade {
    /// The list scrolled, or the pointer or the thumb let go, at `now`.
    pub(crate) fn touch(&mut self, now: Instant) {
        self.used = Some(now);
    }

    /// How the bar draws at `now`, lit while hovered or held.
    pub(crate) fn shade(&self, now: Instant, highlight: Highlight) -> Shade {
        match (highlight, self.used) {
            (Highlight::Lit, Some(_) | None) => Shade::Lit,
            (Highlight::Unlit, None) => Shade::Hidden,
            (Highlight::Unlit, Some(used)) => {
                let idle = now.saturating_duration_since(used);
                if idle < HOLD {
                    Shade::Rest
                } else if idle < HOLD + FADE {
                    let step = idle.saturating_sub(HOLD).as_millis()
                        / (FADE.as_millis() / u128::from(STEPS));
                    Shade::Fading(u8::try_from(step).map_or(STEPS, |step| step + 1).min(STEPS))
                } else {
                    Shade::Hidden
                }
            }
        }
    }

    /// When the bar next draws differently with nothing else changing: where
    /// the hold ends, then each step of the fade.
    pub(crate) fn next_change(&self, now: Instant, highlight: Highlight) -> Option<Instant> {
        let used = self.used.filter(|_| highlight == Highlight::Unlit)?;
        let idle = now.saturating_duration_since(used);
        if idle < HOLD {
            return Some(used + HOLD);
        }
        let step = FADE / u32::from(STEPS);
        (idle < HOLD + FADE).then(|| {
            let next = idle.saturating_sub(HOLD).as_millis() / step.as_millis() + 1;
            used + HOLD + step * u32::try_from(next).unwrap_or_else(|_| u32::from(STEPS))
        })
    }
}

/// Draws the thumb, whose first row in the track is `top` and which takes
/// `size` rows, in `shade`. The track itself is blank.
pub(crate) fn draw(buf: &mut Buffer, track: Rect, (top, size): (u32, u32), shade: Shade) {
    let (glyph, style) = match shade {
        Shade::Hidden => return,
        Shade::Rest => ("┃", theme::line()),
        Shade::Fading(step) => ("┃", theme::fading(step)),
        Shade::Lit => ("█", theme::lit()),
    };
    for row in top..top.saturating_add(size) {
        let Ok(row) = u16::try_from(row) else {
            break;
        };
        if row >= track.height {
            break;
        }
        if let Some(cell) = buf.cell_mut((track.x, track.y + row)) {
            cell.set_symbol(glyph).set_style(style);
        }
    }
}

#[cfg(test)]
mod tests;
