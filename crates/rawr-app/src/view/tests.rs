mod chrome;
mod entries;
mod files;
mod header;
mod overlay;
mod scrollbar;
mod seek;
mod sessions;

use std::{
    ops::Range,
    time::{Duration, Instant},
};

use ratatui::{
    Terminal,
    backend::TestBackend,
    crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
};
use rawr_core::{
    facts::{EntryId, EntryRole, Facts, Said},
    status::Status,
};

use super::{Hits, draw};
use crate::{
    history::{Ask, History, Reach},
    scrollbar::Track,
    state::{App, Focus, Tab, fixtures::pane},
};

const LEFT: MouseButton = MouseButton::Left;

/// The argument inside `Read(...)` on a rendered activity row.
fn read_arg(row: &str) -> Option<&str> {
    let (_, rest) = row.split_once("Read(")?;
    rest.split_once(')').map(|(arg, _)| arg)
}

/// The `Read(...)` argument shown on each rendered activity row.
fn read_args(entries: &[String]) -> Vec<&str> {
    entries.iter().filter_map(|row| read_arg(row)).collect()
}

/// The row the tabs are in, as the last frame drew it.
fn header_rows_of(rows: &[String]) -> usize {
    rows.iter()
        .position(|row| row.contains("Activity"))
        .expect("the tabs are drawn")
}

fn at(start: Instant, ms: u64) -> Instant {
    start + Duration::from_millis(ms)
}

/// The tool call number `place`, one line folded.
fn call(place: usize, text: &str) -> Said {
    Said {
        id: EntryId {
            line: u64::try_from(place).expect("a small number") * 100,
            index: 0,
        },
        at: None,
        text: text.to_owned(),
        role: EntryRole::Tool {
            name: "Read".to_owned(),
        },
        more: None,
        call: None,
        result: None,
    }
}

/// The facts of a transcript read whole, which keep the calls `places`
/// among `total`.
fn calls(places: Range<usize>, total: usize) -> Facts {
    Facts {
        activity: places
            .map(|place| call(place, &format!("file-{place}.rs")))
            .collect(),
        activity_total: total,
        whole: true,
        ..Facts::default()
    }
}

/// A session's activity of `count` calls, oldest first, shown on a screen
/// the tests resize.
struct Rig {
    app: App,
    history: History,
    /// Where the last frame left the view.
    reach: Option<Reach>,
    /// Where the last frame put what takes a click.
    hits: Hits,
    terminal: Terminal<TestBackend>,
}

impl Rig {
    fn new(count: usize) -> Self {
        Self::with(calls(0..count, count))
    }

    fn with(facts: Facts) -> Self {
        let mut app = App::new(None);
        app.set_panes(vec![pane(
            "block-a",
            "alpha/one",
            Status::Idle,
            &["Fix login"],
        )]);
        app.view.tab = Tab::Activity;
        app.cols = 120;
        let mut history = History::default();
        history.merge(facts);
        Self {
            app,
            history,
            reach: None,
            hits: Hits::default(),
            terminal: Terminal::new(TestBackend::new(120, 40)).expect("a test terminal"),
        }
    }

    /// Draws a frame, as the loop does, and returns what it shows.
    fn draw(&mut self) -> Vec<String> {
        self.frame();
        let buffer = self.terminal.backend().buffer();
        (0..buffer.area.height)
            .map(|y| {
                (0..buffer.area.width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect()
    }

    /// Draws a frame and keeps where it scrolled to.
    fn frame(&mut self) {
        let agent = self.app.current().cloned();
        let shown = agent.as_ref().map(|agent| (agent, Some(&self.history)));
        let mut hits = None;
        self.terminal
            .draw(|frame| hits = Some(draw(frame, &mut self.app, shown)))
            .expect("the app draws");
        let hits = hits.expect("a frame was drawn");
        self.app.settle(&hits.tops, hits.anchor, &hits.bars);
        self.app.cols = hits.area.width;
        self.reach = hits.reach;
        self.app.found_seek(hits.seek);
        self.hits = hits;
    }

    /// The entries a frame shows, one text each.
    fn entries(&mut self) -> Vec<String> {
        self.draw()
            .into_iter()
            .filter(|line| line.contains("Read("))
            .map(|line| line.trim().to_owned())
            .collect()
    }

    /// Draws a frame and joins its trimmed rows for snapshots.
    fn screen(&mut self) -> String {
        self.draw()
            .into_iter()
            .map(|row| row.trim_end().to_owned())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// How many entries have been laid out.
    fn laid(&self) -> usize {
        self.app.layouts.laid()
    }

    fn scroll(&mut self, lines: i64) {
        self.app.scroll_lines(Focus::Session, lines);
    }

    /// The pages the loop would ask for after the last frame: none while
    /// the view is held for a thumb.
    fn asks(&mut self) -> Vec<Ask> {
        if self.app.holds_view() {
            return Vec::new();
        }
        let reach = self.reach;
        reach
            .and_then(|reach| self.history.settle(reach, 200))
            .into_iter()
            .collect()
    }

    /// The pointer's report `kind` at `column`, `row`, over what the last
    /// frame drew there.
    fn pointer(&mut self, kind: MouseEventKind, column: u16, row: u16) {
        let under = self.hits.under(column, row);
        self.app.on_mouse(
            MouseEvent {
                kind,
                column,
                row,
                modifiers: KeyModifiers::NONE,
            },
            under,
        );
    }

    /// The session list's scrollbar as the last frame drew it.
    fn track(&self) -> Track {
        self.hits
            .bars
            .iter()
            .find(|track| track.list == Focus::Session)
            .copied()
            .expect("the list does not fit, so a bar is drawn")
    }

    /// The glyph in each row of the scrollbar's column in the last frame.
    fn glyphs(&self) -> Vec<String> {
        let track = self.track();
        let buffer = self.terminal.backend().buffer();
        (track.area.y..track.area.bottom())
            .map(|y| buffer[(track.area.x, y)].symbol().to_owned())
            .collect()
    }
}
