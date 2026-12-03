//! Column layout transitions, header folding, drawers, and pointer hover
//! timers.

use std::time::{Duration, Instant};

use rawr_core::protocol::{Arrangement, Focus};
use rawr_core::status::Status;

use super::App;
use super::model::{
    AWAY, Drawer, FOLD, FULL, Fold, GRACE, HeaderFold, Move, Peek, PeekDirection, PointerPlace,
    RAIL, Under, eased, span, widths,
};

impl App {
    /// How long the last move of focus takes: the farthest any border goes.
    fn move_span(&self) -> Duration {
        let Some(moved) = self.moved else {
            return Duration::ZERO;
        };
        // One view at a time slides a few columns in.
        if self.arrangement == Arrangement::Single {
            return span(10);
        }
        let to = widths(self.lead, self.total(), self.wants);
        let far = moved
            .from
            .iter()
            .zip(to)
            .map(|(a, b)| a.abs_diff(b))
            .max()
            .unwrap_or(0);
        span(far)
    }

    /// How far the last move of focus has come, from 0 to 1, eased out.
    pub(crate) fn progress(&self) -> f32 {
        self.moved
            .map_or(1.0, |moved| eased(moved.at.elapsed(), self.move_span()).1)
    }

    /// Each column's width on screen now, as the last move has brought it.
    pub(crate) fn layout(&self) -> [u16; 2] {
        let total = self.total();
        let to = widths(self.lead, total, self.wants);
        let Some(moved) = self.moved else {
            return to;
        };
        let progress = self.progress();
        let mix = |a: u16, b: u16| -> u16 {
            let at = f32::from(a) + (f32::from(b) - f32::from(a)) * progress;
            // The result lies between two u16 values, so it fits.
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the value is rounded and floored at zero, and lies between two u16 values"
            )]
            let at = at.round().max(0.0) as u16;
            at
        };
        let first = mix(moved.from[0], to[0]).min(total);
        [first, total - first]
    }

    /// Marks a move from the columns as they stand, so a move that cuts
    /// into another starts where that one had got to.
    pub(super) fn start_move(&mut self, was: Focus) {
        let mut from = self.layout();
        // A drawer that is out becomes its column at the width it is drawn,
        // taking the room from the widest of the others.
        if let Some((column, out)) = self.drawn() {
            let full = self.drawer_full(column);
            #[expect(
                clippy::as_conversions,
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "the value is rounded and floored at zero, and lies between two u16 values"
            )]
            let wide = (f32::from(RAIL) + (f32::from(full) - f32::from(RAIL)) * out)
                .round()
                .max(0.0) as u16;
            let total = self.total();
            from = if column.column() == 0 {
                [wide.min(total), total.saturating_sub(wide)]
            } else {
                [total.saturating_sub(wide), wide.min(total)]
            };
        }
        self.moved = Some(Move {
            was,
            from,
            at: Instant::now(),
        });
    }

    /// How far the session header is folded to one row, from 0 to 1, eased.
    pub(crate) fn folded(&self) -> f32 {
        let to = if self.fold.folded { 1.0 } else { 0.0 };
        let (t, eased) = eased(self.now.saturating_duration_since(self.fold.at), FOLD);
        if t >= 1.0 {
            to
        } else {
            self.fold.from + (to - self.fold.from) * eased
        }
    }

    /// Folds the header, or unfolds it, from where it stands now so a
    /// reversal never jumps.
    pub(super) fn fold_to(&mut self, target: HeaderFold) {
        let folded = target == HeaderFold::Folded;
        if self.fold.folded == folded {
            return;
        }
        self.fold = Fold {
            folded,
            at: self.now,
            from: self.folded(),
        };
        if !folded {
            self.peek = None;
        }
    }

    /// How far the folded header is drawn out over the list, from 0 to 1,
    /// eased; none once it has slid back.
    pub(crate) fn peeked(&self) -> Option<f32> {
        let peek = self.peek?;
        let (t, eased) = eased(self.now.saturating_duration_since(peek.at), FOLD);
        if peek.open {
            Some(eased)
        } else if t < 1.0 {
            Some(1.0 - eased)
        } else {
            None
        }
    }

    /// Draws the folded header out, or slides it back, from where it stands
    /// now so a reversal never jumps.
    pub(super) fn peek_out(&mut self, direction: PeekDirection) {
        let open = direction == PeekDirection::Open;
        if self.peek.is_some_and(|peek| peek.open == open) {
            return;
        }
        let Some(out) = self.peeked() else {
            self.peek = open.then_some(Peek { at: self.now, open });
            return;
        };
        // The curve is the drawer's: see [`App::draw_out`].
        let t = if open {
            1.0 - (1.0 - out).cbrt()
        } else {
            1.0 - out.cbrt()
        };
        let at = self.now.checked_sub(FOLD.mul_f32(t)).unwrap_or(self.now);
        self.peek = Some(Peek { at, open });
    }

    /// How many rows the header takes unfolded.
    pub(crate) const fn header_rows(&self) -> u16 {
        self.header_rows
    }

    /// Notes how many rows the unfolded header took in the last frame.
    pub(crate) const fn note_header(&mut self, rows: Option<u16>) {
        if let Some(rows) = rows {
            self.header_rows = rows;
        }
    }

    /// How wide `column` is when drawn out all the way.
    pub(crate) fn drawer_full(&self, column: Focus) -> u16 {
        self.wants[column.index()].min(self.cols.saturating_sub(2 + RAIL))
    }

    /// How long the drawer of `column` takes to open or shut.
    fn drawer_span(&self, column: Focus) -> Duration {
        span(self.drawer_full(column).saturating_sub(RAIL))
    }

    /// Whether the screen changes with the clock: a pane works, so the
    /// spinner turns, or focus is still moving.
    pub(crate) fn animating(&self) -> bool {
        self.panes.iter().any(|pane| pane.status == Status::Working) || self.moving()
    }

    /// Moves focus to `column`, marking the move for the screen. The
    /// columns reflow, so a drawer has nothing left to cover.
    pub(super) fn focus_on(&mut self, column: Focus) {
        if !self.may_focus(column) {
            return;
        }
        if column != self.lead {
            self.start_move(self.lead);
            self.lead = column;
            self.drawer = None;
            self.peek = None;
        }
        if column != self.focus {
            self.focus = column;
            self.filtering = false;
        }
    }

    /// Focuses `column` after a click in it. One drawn in full keeps the
    /// columns where they are; a folded one is laid out around.
    pub(super) fn focus_here(&mut self, column: Focus) {
        if !self.may_focus(column) {
            return;
        }
        let full = self.arrangement == Arrangement::Rails
            && self
                .layout()
                .get(column.column())
                .is_some_and(|wide| *wide >= FULL);
        if full {
            if column != self.focus {
                self.focus = column;
                self.filtering = false;
            }
        } else {
            self.focus_on(column);
        }
    }

    /// The column the columns are laid out around.
    pub(crate) const fn lead(&self) -> Focus {
        self.lead
    }

    /// How far the drawer is out, from 0 to 1, eased; none once it has shut.
    pub(crate) fn drawn(&self) -> Option<(Focus, f32)> {
        let drawer = self.drawer?;
        let (t, eased) = eased(drawer.at.elapsed(), self.drawer_span(drawer.column));
        if drawer.open {
            Some((drawer.column, eased))
        } else if t < 1.0 {
            Some((drawer.column, 1.0 - eased))
        } else {
            None
        }
    }

    /// Draws `column` out, or shuts the drawer when `column` is none,
    /// starting from where the drawer is now so a reversal never jumps.
    pub(super) fn draw_out(&mut self, column: Option<Focus>) {
        let now = self.drawn();
        let (target, open) = match (column, now) {
            (Some(column), _) => (column, true),
            (None, Some((column, _))) => (column, false),
            (None, None) => {
                self.drawer = None;
                return;
            }
        };
        if self
            .drawer
            .is_some_and(|drawer| drawer.column == target && drawer.open == open)
        {
            return;
        }
        // Start the curve where the drawer stands: an out-ness `o` sits at
        // time `1 - cbrt(1 - o)` opening, and `1 - cbrt(o)` closing.
        let out = match now {
            Some((column, out)) if column == target => out,
            _ => 0.0,
        };
        let t = if open {
            1.0 - (1.0 - out).cbrt()
        } else {
            1.0 - out.cbrt()
        };
        let at = Instant::now()
            .checked_sub(self.drawer_span(target).mul_f32(t))
            .unwrap_or_else(Instant::now);
        self.drawer = Some(Drawer {
            column: target,
            at,
            open,
        });
    }

    /// Whether focus is still moving on screen, so frames come fast.
    pub(crate) fn moving(&self) -> bool {
        self.moved
            .is_some_and(|moved| moved.at.elapsed() < self.move_span())
            || self
                .drawer
                .is_some_and(|drawer| drawer.at.elapsed() < self.drawer_span(drawer.column))
            || self.now.saturating_duration_since(self.fold.at) < FOLD
            || self
                .peek
                .is_some_and(|peek| self.now.saturating_duration_since(peek.at) < FOLD)
    }

    /// Opens or shuts the drawer as the pointer moves. It opens on a rail,
    /// and shuts once the pointer is past its border by a little slack; a
    /// pointer back in it soon after, or on its rail, opens it again.
    pub(super) fn follow_pointer(&mut self, place: PointerPlace, under: Under) {
        // A report on the window's outer cells may be the pointer outside it:
        // the drawer waits a moment, in case it comes back (see `tick`).
        if place == PointerPlace::Border {
            if self.outside.is_none() {
                self.outside = Some(Instant::now());
            }
            return;
        }
        self.outside = None;
        self.follow_drawer(under);
        self.follow_header(under);
    }

    /// Opens or shuts the folded header as the pointer moves: it draws out
    /// on the folded row and slides back once the pointer has left it and
    /// the header drawn out, as the drawer does.
    fn follow_header(&mut self, under: Under) {
        if under.fold {
            self.peek_out(PeekDirection::Open);
            return;
        }
        let Some(peek) = self.peek else {
            return;
        };
        if peek.open {
            if !under.peek {
                self.peek_left = Some(self.now);
                self.peek_out(PeekDirection::Close);
            }
        } else if under.peek
            && self
                .peek_left
                .is_some_and(|left| self.now.saturating_duration_since(left) < GRACE)
        {
            self.peek_out(PeekDirection::Open);
        }
    }

    /// Opens or shuts the drawer as the pointer moves.
    fn follow_drawer(&mut self, under: Under) {
        let Some(drawer) = self.drawer else {
            if let Some(column) = under.rail {
                self.draw_out(Some(column));
            }
            return;
        };
        if let Some(column) = under.rail {
            self.draw_out(Some(column));
        } else if drawer.open {
            if !under.keep {
                self.left = Some(Instant::now());
                self.draw_out(None);
            }
        } else if under.on_rail
            || (under.keep && self.left.is_some_and(|left| left.elapsed() < GRACE))
        {
            self.draw_out(Some(drawer.column));
        }
    }

    /// When the loop must wake with no input: when a pointer past the
    /// window's border has been away long enough to shut the drawer.
    pub(crate) fn wake_at(&self) -> Option<Instant> {
        self.outside
            .filter(|_| {
                self.drawer.is_some_and(|drawer| drawer.open)
                    || self.peek.is_some_and(|peek| peek.open)
            })
            .map(|since| since + AWAY)
    }

    /// Shuts the drawer and the header drawn out once the pointer has stayed
    /// past the window's border, and returns whether it shut one. A pointer
    /// that has stayed away with both shut is forgotten, so one opened later
    /// is not shut for it.
    pub(crate) fn tick(&mut self) -> bool {
        if self.outside.is_none_or(|since| since.elapsed() < AWAY) {
            return false;
        }
        self.outside = None;
        let drawer = self.drawer.is_some_and(|drawer| drawer.open);
        let header = self.peek.is_some_and(|peek| peek.open);
        if drawer {
            self.left = Some(Instant::now());
            self.draw_out(None);
        }
        if header {
            self.peek_left = Some(self.now);
            self.peek_out(PeekDirection::Close);
        }
        drawer || header
    }

    /// Whether `column` is drawn out over the others.
    pub(crate) fn out(&self, column: Focus) -> bool {
        self.drawer
            .is_some_and(|drawer| drawer.open && drawer.column == column)
    }
}
