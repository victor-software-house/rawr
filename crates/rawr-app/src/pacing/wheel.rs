//! Wheel batch queuing and fast-stream beat estimation for frame pacing.

use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

/// How many reports the beat's line is fitted to.
pub(super) const BEAT_REPORTS: usize = 16;

/// The beat engages after this many reports of a stream.
const BEAT_FIRST_REPORTS: usize = 4;

/// Where in the gap between two reports the beat falls: 0 just after the
/// latest a report can come, 1 at the earliest the next can.
const BEAT_SHARE: f64 = 0.5;

/// The beat moves later by at most this much a frame, so no gap between
/// frames grows enough to leave a display refresh with nothing new.
pub(super) const BEAT_STEP: Duration = Duration::from_micros(300);

/// A stream whose spacing is less than this many microseconds from the
/// clock's period counts as one at the clock's rate. Keep it at or under
/// [`BEAT_STEP`].
const BEAT_SAME_RATE_US: u32 = 300;

/// How far past the latest a report of a stream at the clock's rate came
/// the beat falls, in widths of the band its reads jitter over.
const BEAT_SAME_RATE_MARGIN: f64 = 0.5;

/// Wheel reports that wait for a frame of the clock to move a list.
///
/// A terminal hands a trackpad's reports over in batches,
/// several at one moment, once per event of the trackpad driver.
/// Applying each batch in the next frame moves the list by a dozen lines,
/// then by none, when the batches come slower than the clock.
///
/// A batch that comes within `catch_up_frames` frames of the one before
/// is spread over the frames until the next is due instead.
/// Each of its reports is shown within as many frames as the gap.
///
/// So batches every other frame move the list in even halves,
/// and batches once a frame move it on the next frame.
///
/// Any other batch, the first of a gesture, moves the list on the next frame,
/// so motion starts with its biggest step and stops at most
/// `catch_up_frames` frames after the last report.
///
/// Each frame takes the fewest whole reports
/// that keep every report within its frames, so the steps stay even.
/// Reports read since the last frame that span `together` or more
/// are a stream faster than the clock, not a batch.
/// That frame takes every report queued.
#[derive(Debug, Default)]
pub(crate) struct WheelQueue {
    reports: VecDeque<WheelReport>,
    stepped: Option<Instant>,
    /// When the last batch began.
    moment: Option<Instant>,
    /// The frames the last batch's reports must be shown within.
    within: usize,
}

#[derive(Debug)]
struct WheelReport {
    rows: i32,
    at: Instant,
    /// Frames stepped since the report was queued.
    frames: usize,
    within: usize,
}

impl WheelQueue {
    /// Queue a report of `rows` read at `at`.
    pub(crate) fn push(&mut self, rows: i32, at: Instant) {
        self.reports.push_back(WheelReport {
            rows,
            at,
            frames: 0,
            within: 1,
        });
    }

    pub(crate) fn pending(&self) -> bool {
        !self.reports.is_empty()
    }

    /// Drops the reports waiting for a frame.
    pub(crate) fn clear(&mut self) {
        self.reports.clear();
    }

    /// The reports waiting for a frame.
    pub(crate) fn queued(&self) -> usize {
        self.reports.len()
    }

    /// True when a report no frame has stepped yet came less than
    /// `together` after the batch the last step began, as the rest of a
    /// batch a terminal handed over in two reads does.
    pub(crate) fn joins_batch(&self, together: Duration) -> bool {
        self.moment.is_some_and(|m| {
            self.reports
                .iter()
                .any(|r| r.frames == 0 && r.at.saturating_duration_since(m) < together)
        })
    }

    /// The signed rows to move in the frame drawn at `now`, on a clock of
    /// `period`. Reports less than `together` apart came at one moment, as
    /// a batch.
    pub(crate) fn step(
        &mut self,
        catch_up_frames: usize,
        together: Duration,
        period: Duration,
        now: Instant,
    ) -> i64 {
        for r in &mut self.reports {
            if r.frames == 0 {
                if self
                    .moment
                    .is_none_or(|m| r.at.saturating_duration_since(m) >= together)
                {
                    let gap = self.moment.map(|m| {
                        usize::try_from(
                            (r.at.saturating_duration_since(m) + period / 2).as_nanos()
                                / period.as_nanos(),
                        )
                        .unwrap_or(usize::MAX)
                    });
                    // The first batch of a gesture has no gap within the
                    // catch-up frames.
                    self.within = gap
                        .filter(|&n| n <= catch_up_frames)
                        .map_or(1, |n| n.max(1));
                    self.moment = Some(r.at);
                }
                r.within = self.within;
            }
            r.frames += 1;
        }
        let mut fresh = self
            .reports
            .iter()
            .map(|r| r.at)
            .filter(|&at| self.stepped.is_none_or(|s| at >= s));
        let first = fresh.next();
        let stream = first
            .zip(fresh.next_back())
            .is_some_and(|(first, last)| last.saturating_duration_since(first) >= together);
        self.stepped = Some(now);
        // The first `i + 1` reports go in the frames report `i` has left.
        let reports = if stream {
            self.reports.len()
        } else {
            self.reports
                .iter()
                .enumerate()
                .map(|(i, r)| (i + 1).div_ceil((r.within + 1).saturating_sub(r.frames).max(1)))
                .max()
                .unwrap_or(0)
        };
        (0..reports)
            .filter_map(|_| self.reports.pop_front())
            .map(|r| i64::from(r.rows))
            .sum()
    }
}

/// Where the clock ticks in a wheel stream as fast as it or faster.
///
/// A tick that lands on a report takes it or leaves it for the next frame by a
/// few microseconds of jitter, so a frame takes one report fewer or more than
/// the one before.
///
/// Once a stream gives a frame two reports or more at a steady spacing, the
/// beat moves into the gap between two reports, [`BEAT_SHARE`] of the way from
/// the latest a report can come to the earliest the next can.
///
/// The spacing and each report's offset from it are fitted to the read times
/// of the last [`BEAT_REPORTS`] reports.
/// So the gap is what the jitter leaves of the spacing.
///
/// A stream whose spacing is less than [`BEAT_SAME_RATE_US`] from the
/// period gives a frame one report, and the clock rests between reports.
/// So a report read past its tick draws on its read,
/// and the frame gaps take the reads' jitter.
///
/// Its beat moves into the gap after each report,
/// [`BEAT_SAME_RATE_MARGIN`] times the jitter past the latest a report can
/// come, and by at most [`BEAT_STEP`] a frame either way.
/// So every report waits for an even tick.
///
/// Any other stream keeps its tick.
/// The beat engages after [`BEAT_FIRST_REPORTS`].
/// A stream after a rest whose first two reports keep the spacing of the last
/// stream that filled the window takes that stream's spacing and jitter at
/// once.
#[derive(Debug, Default)]
pub(crate) struct WheelBeat {
    reads: VecDeque<Instant>,
    /// The spacing and the width of the jitter about it, in seconds, of the
    /// last stream that filled the window. A stream after a rest starts from it
    /// on its first report, and keeps it while its reads stay within that
    /// width.
    known: Option<(f64, f64)>,
}

impl WheelBeat {
    /// Forget the reports before a rest; keep what the last full window found.
    pub(crate) fn restart(&mut self) {
        self.reads.clear();
    }

    /// A report read at `at`, keeping the last [`BEAT_REPORTS`].
    pub(crate) fn read(&mut self, at: Instant) {
        self.reads.push_back(at);
        while self.reads.len() > BEAT_REPORTS {
            self.reads.pop_front();
        }
    }

    fn fit_band(&mut self, ys: &[f64]) -> Option<(f64, f64, f64, f64, f64)> {
        if ys.len() >= BEAT_REPORTS {
            let (base, spacing, lo, hi) = fit(ys, None);
            self.known = Some((spacing, hi - lo));
            return Some((base, spacing, lo, hi, hi - lo));
        }
        self.known
            .and_then(|(spacing, band)| {
                let (base, _, lo, hi) = fit(ys, Some(spacing));
                (hi - lo <= band).then_some((base, spacing, lo, hi, band))
            })
            .or_else(|| {
                (ys.len() >= BEAT_FIRST_REPORTS).then(|| {
                    let (base, spacing, lo, hi) = fit(ys, None);
                    (base, spacing, lo, hi, hi - lo)
                })
            })
    }

    /// The tick near `next` that falls in the gap between reports, by the rule
    /// above for a clock of `period`, or None while the stream is too short
    /// to know, jitters across its whole spacing, or keeps its tick.
    pub(crate) fn tick_near(&mut self, next: Instant, period: Duration) -> Option<Instant> {
        let first = *self.reads.front()?;
        let ys: Vec<f64> = self
            .reads
            .iter()
            .map(|at| at.duration_since(first).as_secs_f64())
            .collect();
        let (base, spacing, lo, hi, band) = self.fit_band(&ys)?;
        // The reads sit somewhere in a band `band` wide: its top is no later
        // than `lo + band`, and the next report's band starts no sooner
        // than `hi - band + spacing`.
        let gap = f64::mul_add(2.0, -band, spacing) + (hi - lo);
        let frame = period.as_secs_f64();
        let twice = (frame / spacing).round() >= 2.0;
        let same_rate = (spacing - frame).abs() * 1e6 < f64::from(BEAT_SAME_RATE_US);
        if spacing <= 0.0 || gap <= 0.0 {
            return None;
        }
        if twice {
            let offset = BEAT_SHARE.mul_add(gap, base + lo + band);
            let k = (next.duration_since(first).as_secs_f64() - offset) / spacing;
            // On a stream's first report the tick is a period after it, on the
            // report two spacings on. The gap before that report would leave
            // the next frame one report, so the tick moves toward the gap
            // after it.
            let k = if ys.len() == 1 { k.ceil() } else { k.round() };
            Some(first + Duration::from_secs_f64(k.mul_add(spacing, offset)))
        } else if same_rate {
            // The tick before a report never fires while the clock rests, so
            // the tick is the one after the report still to come. A
            // tick too late only keeps one report waiting, so it moves sooner
            // no faster than later.
            let offset = base + lo + band + (BEAT_SAME_RATE_MARGIN * band).min(BEAT_SHARE * gap);
            #[expect(
                clippy::cast_precision_loss,
                clippy::as_conversions,
                reason = "a count of wheel reports in one batch, far below 2^53"
            )]
            let tick = first + Duration::from_secs_f64((ys.len() as f64).mul_add(spacing, offset));
            #[expect(
                clippy::unchecked_time_subtraction,
                reason = "next is a tick on a monotonic clock that began long before the app, and the step is a fraction of a frame"
            )]
            let floor = next - BEAT_STEP;
            Some(tick.max(floor))
        } else {
            None
        }
    }
}

/// A least-squares line through (report, read time) for read times `ys` in
/// seconds, with the slope `spacing` when given: its value at the first report,
/// its slope, and the lowest and highest residual.
#[expect(
    clippy::cast_precision_loss,
    clippy::as_conversions,
    reason = "a count of wheel reports in one batch, far below 2^53"
)]
fn fit(ys: &[f64], spacing: Option<f64>) -> (f64, f64, f64, f64) {
    let n = ys.len() as f64;
    let mean_x = (n - 1.0) / 2.0;
    let mean_y = ys.iter().sum::<f64>() / n;
    let spacing = spacing.unwrap_or_else(|| {
        let (sxy, sxx) = ys
            .iter()
            .enumerate()
            .fold((0.0, 0.0), |(sxy, sxx), (i, y)| {
                let dx = i as f64 - mean_x;
                (dx.mul_add(y - mean_y, sxy), dx.mul_add(dx, sxx))
            });
        sxy / sxx
    });
    let base = spacing.mul_add(-mean_x, mean_y);
    let (lo, hi) = ys
        .iter()
        .enumerate()
        .map(|(i, y)| spacing.mul_add(-(i as f64), y - base))
        .fold((f64::MAX, f64::MIN), |(lo, hi), r| (lo.min(r), hi.max(r)));
    (base, spacing, lo, hi)
}
