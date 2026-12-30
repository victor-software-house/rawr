//! Frame pacing: a fixed clock for the frames that move a list, and the
//! wheel reports that wait for it.
//!
//! A terminal hands a trackpad's wheel reports over in batches, and a
//! mouse wheel's at its own rate. Moving a list by each batch in the frame
//! that reads it gives frames spaced as the reports are, so the motion
//! follows the trackpad's jitter. Here the loop draws on a clock, spreads
//! each batch over the frames until the next is due, and places the
//! clock's beat between the reports of a fast stream.

mod wheel;

use std::time::{Duration, Instant};

#[cfg(test)]
use wheel::BEAT_REPORTS;
use wheel::{BEAT_STEP, WheelBeat, WheelQueue};

use crate::state::{ByFocus, Focus};

/// Frames a second while a list moves. 125 is the polling rate of a USB
/// mouse, so a held wheel never outruns the clock.
const FPS: u32 = 125;

/// How many frames of the clock a batch may wait for the one before it to
/// finish: a batch that comes within this many frames of the last is
/// spread over the frames until the next is due.
const CATCH_UP_FRAMES: usize = 2;

/// A report that comes this many periods after the last frame that moved a
/// list starts a gesture, and draws at once.
const REST_FRAMES: u32 = 2;

/// Reports less than this far apart came in one write, as a batch.
const TOGETHER: Duration = Duration::from_millis(2);

/// The lines each list moves in one frame.
pub(crate) type Moves = ByFocus<i64>;

/// The fixed frame clock: ticks at an even period, whatever else wakes the
/// loop.
#[derive(Debug)]
pub(crate) struct Clock {
    period: Duration,
    next: Instant,
}

impl Clock {
    pub(crate) fn new(fps: u32, now: Instant) -> Self {
        Self {
            period: Duration::from_secs_f64(1.0 / f64::from(fps)),
            next: now,
        }
    }

    pub(crate) fn next(&self) -> Instant {
        self.next
    }

    pub(crate) fn period(&self) -> Duration {
        self.period
    }

    /// A frame drawn outside the clock moves the beat to one period after
    /// it, so frames stay evenly spaced instead of landing a tick apart and
    /// then a tick and a half.
    pub(crate) fn rephase(&mut self, now: Instant) {
        self.next = now + self.period;
    }

    /// A wake after a rest keeps the beat: the tick comes no sooner than one
    /// period after the last, and the beat counts from it.
    ///
    /// Without it a batch that came just after a tick nobody waited for
    /// drew at once and the next tick stayed on the old beat.
    /// So a batch's two frames came 6 to 10 ms apart,
    /// and a 120 Hz display showed no motion on some refreshes.
    pub(crate) fn wake(&mut self, now: Instant) {
        self.next = self.next.max(now);
    }

    /// Move the next tick toward `at`, where a fast wheel stream's beat falls:
    /// at once when that is sooner, else by at most `step` a frame, so no
    /// gap grows enough to leave a display refresh with nothing new.
    pub(crate) fn align(&mut self, at: Instant, step: Duration) {
        self.next = at.min(self.next + step);
    }

    /// When a tick is due at `now`, the tick after it, without moving there:
    /// one period on, or one period after `now` when the clock fell behind.
    pub(crate) fn peek(&self, now: Instant) -> Option<Instant> {
        if now < self.next {
            return None;
        }
        let after = self.next + self.period;
        Some(if after < now { now + self.period } else { after })
    }

    /// Move to `after`, the tick `peek` gave.
    pub(crate) fn take(&mut self, after: Instant) {
        self.next = after;
    }

    /// True when a tick is due; moves to the following tick.
    #[cfg(test)]
    pub(crate) fn tick(&mut self, now: Instant) -> bool {
        let Some(after) = self.peek(now) else {
            return false;
        };
        self.take(after);
        true
    }
}

/// A wheel report: the list it scrolls, how many lines, and when the input
/// thread read it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Report {
    pub(crate) list: Focus,
    pub(crate) rows: i32,
    pub(crate) at: Instant,
}

/// What the loop woke with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Wake<'a> {
    /// When the loop woke.
    pub(crate) now: Instant,
    /// The wheel reports read since the last wake, oldest first.
    pub(crate) reports: &'a [Report],
    /// A key or a click asks for a frame at once.
    pub(crate) urgent: bool,
    /// Something changed that the next frame shows, such as a message from
    /// the daemon, the pointer's hover or a spinner's turn. It draws on the
    /// clock's next tick: at once when the clock rests, since its tick is
    /// then due.
    pub(crate) dirty: bool,
    /// Focus or a drawer is on the move. It draws every 16 ms, a change waits
    /// for those frames, and the wake after the move ends draws its last frame.
    pub(crate) moving: bool,
}

/// How long a frame that moves focus or a drawer waits for the next.
const MOVE_FRAME: Duration = Duration::from_millis(16);

/// A frame the wheel moves sleeps until this long before its tick, then spins
/// to the tick, so it draws on the beat whatever the sleep overshoots by.
pub(crate) const SPIN_LEAD: Duration = Duration::from_micros(1400);

/// A sleep shorter than this costs more than it saves, so the loop spins
/// instead.
pub(crate) const MIN_SLEEP: Duration = Duration::from_micros(200);

/// When the loop next wakes with nothing to read, and how.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wait {
    pub(crate) at: Instant,
    /// Whether to sleep until [`SPIN_LEAD`] before then and spin the rest. Only
    /// a frame the wheel moves does; every other frame only sleeps.
    pub(crate) spin: bool,
}

/// The loop's pacing decisions: when it wakes, whether a wake draws, and how
/// many lines each list moves in the frame.
#[derive(Debug)]
pub(crate) struct Pacer {
    clock: Clock,
    beat: WheelBeat,
    queues: ByFocus<WheelQueue>,
    /// When the last frame drew.
    drew: Instant,
    /// When the last frame that moved a list drew.
    moved: Option<Instant>,
    /// Whether something changed since the last frame, which waits for the
    /// clock's tick.
    dirty: bool,
    /// Whether focus or a drawer was on the move at the last wake.
    was_moving: bool,
}

/// Whether a column or drawer transition is actively animating frames.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum Motion {
    Moving,
    Still,
}

impl Pacer {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            clock: Clock::new(FPS, now),
            beat: WheelBeat::default(),
            queues: ByFocus::default(),
            drew: now,
            moved: None,
            dirty: false,
            was_moving: false,
        }
    }

    /// Whether any list has a report waiting for a frame.
    fn pending(&self) -> bool {
        self.queues.as_refs().into_iter().any(WheelQueue::pending)
    }

    /// A scroll was set another way, so the wheel reports read before it, for
    /// the lists whose scroll it was, no longer apply: those in the queues and
    /// those in `reports`, which this wake has yet to queue. Reports read
    /// after it stay.
    pub(crate) fn reset(&mut self, lists: &[Focus], reports: &mut Vec<Report>) {
        for list in lists {
            self.queues.get_mut(*list).clear();
        }
        reports.retain(|report| !lists.contains(&report.list));
    }

    /// When the loop must wake next, and how: at the clock's tick while a
    /// report waits or a change waits for it, a frame of a move on from the
    /// last frame while `motion` is [`Motion::Moving`], and at each of
    /// `others`, such as the spinner's next turn. At rest, never.
    pub(crate) fn wait(&self, motion: Motion, others: &[Option<Instant>]) -> Option<Wait> {
        let moving = motion == Motion::Moving;
        // A change waits for a move's own frames while one runs.
        let tick = (self.pending() || (self.dirty && !moving)).then(|| self.clock.next());
        let frame = moving.then(|| self.drew + MOVE_FRAME);
        let other = others.iter().flatten().copied().min();
        let soonest = [tick, frame, other].into_iter().flatten().min()?;
        Some(Wait {
            at: soonest,
            spin: self.pending() && tick == Some(soonest),
        })
    }

    /// The loop woke: queue the wheel reports it read, and decide whether to
    /// draw. A frame comes with the lines each list moves in it.
    ///
    /// A report that ends a rest, and a key or a click, draw at once; a frame
    /// drawn outside the clock moves its beat. Reports that come while the
    /// clock runs wait for its next tick, which draws when a report waits.
    /// So does a change, such as a message from the daemon.
    pub(crate) fn wake(&mut self, wake: &Wake<'_>) -> Option<Moves> {
        let now = wake.now;
        let period = self.clock.period();
        let clock_resting = !self.pending();
        let mut restarted = false;
        for report in wake.reports {
            let resting = !self.pending()
                && self.moved.is_none_or(|at| {
                    report.at.saturating_duration_since(at) >= period * REST_FRAMES
                });
            if resting {
                self.beat.restart();
            }
            self.beat.read(report.at);
            self.queues
                .get_mut(report.list)
                .push(report.rows, report.at);
            restarted |= resting;
        }
        // A batch that ends a rest is spread over frames counted from the
        // wake that read it. The rest of a batch read in two parts keeps the
        // beat of the frame its first part drew. A single report keeps the
        // beat: counting from each late read moved the beat later through a
        // held wheel, and every report read before it waited, spinning, for
        // the latest read so far.
        if clock_resting {
            if self
                .queues
                .as_refs()
                .into_iter()
                .any(|queue| queue.joins_batch(TOGETHER))
            {
                self.clock.rephase(self.drew);
            } else if self
                .queues
                .as_refs()
                .into_iter()
                .map(WheelQueue::queued)
                .sum::<usize>()
                >= 2
            {
                self.clock.wake(now);
            }
        }
        // A move draws every `MOVE_FRAME`, and once more when it ends, which
        // shows where it stopped. Until then a change waits for those frames.
        let move_frame = wake.moving && now >= self.drew + MOVE_FRAME;
        let settled = self.was_moving && !wake.moving;
        self.was_moving = wake.moving;
        self.dirty |= wake.dirty || move_frame || settled;
        let changed = self.dirty && (!wake.moving || move_frame);
        // A tick due now is taken whether or not it draws.
        let tick = self.clock.peek(now);
        let on_clock = tick.is_some() && (self.pending() || changed);
        let at_once = wake.urgent || restarted;
        if let Some(after) = tick {
            self.clock.take(after);
        }
        if !on_clock && !at_once {
            return None;
        }
        let mut moves = Moves::default();
        for (queue, rows) in self.queues.as_muts().into_iter().zip(moves.as_muts()) {
            *rows = queue.step(CATCH_UP_FRAMES, TOGETHER, period, now);
        }
        self.drew = now;
        self.dirty = false;
        let scrolled = moves.as_refs().into_iter().any(|rows| *rows != 0);
        if scrolled {
            self.moved = Some(now);
        }
        if restarted || (at_once && !on_clock) {
            self.clock.rephase(now);
        }
        if scrolled && let Some(at) = self.beat.tick_near(self.clock.next(), period) {
            self.clock.align(at, BEAT_STEP);
        }
        Some(moves)
    }
}

#[cfg(test)]
mod tests;
