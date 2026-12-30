//! What the app holds and how keys and the mouse change it. Nothing here
//! draws or reads the terminal, so every event is a plain function of the
//! state.

#[cfg(test)]
pub(crate) mod fixtures;
mod keys;
mod layout;
mod model;
mod mouse;
mod panes;
mod scroll;

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    time::{Duration, Instant},
};

pub use model::Action;
pub(crate) use model::{
    Anchor, Button, ByFocus, Drag, Drawer, FULL, Grip, Link, Move, RAIL, Scroll, Seek, Target,
    Under, interpolate_u16, passes,
};
use model::{Fold, Glide, HEADER_ROWS, Peek, Reaching};
pub use rawr_core::protocol::{Arrangement, Carry, Focus, Pane, Shown, Tab};
pub(crate) use rawr_core::session::{in_temp, is_scratch};
use rawr_core::{catalog::Hit, facts::EntryId, session::Agent};

use crate::{
    history::Lead,
    layouts::Layouts,
    scrollbar::{Fade, Track},
};

#[derive(Debug)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag is its own switch of the view, and each has readers across the app"
)]
pub(crate) struct App {
    pub(crate) panes: Vec<Pane>,
    pub(crate) pane: usize,
    /// Carried view state: focus, arrangement, tab, selected session, search
    /// query, column filters, scratch visibility, and desired column widths.
    pub(crate) view: Carry,
    /// The column the search returns to.
    back: Focus,
    /// The column the columns are laid out around. Keys move it with focus;
    /// a click in a column already drawn in full moves focus alone, so the
    /// columns stay where they are.
    lead: Focus,
    /// The column focus last left, and when, for the move on screen.
    pub(crate) moved: Option<Move>,
    pub(crate) link: Link,
    pub(crate) results: Vec<Hit>,
    /// Whether the transcripts are still being read for the current query.
    pub(crate) deep: bool,
    /// How many transcripts the deep search has read, of how many.
    pub(crate) read: (usize, usize),
    pub(crate) result: usize,
    /// Whether the keys type into the focused column's filter.
    pub(crate) filtering: bool,
    pub(crate) help: bool,
    /// One line for the search box's border, such as the Rex app's refusal.
    pub(crate) notice: Option<String>,
    /// Rex block ID awaiting a second `s` press to confirm forced suspend
    /// after an unsent prompt draft refusal.
    pending_force_suspend: Option<String>,
    /// The block this app runs in, so its own pane is marked.
    pub(crate) here: Option<String>,
    /// What the pointer is over.
    pub(crate) hover: Option<Target>,
    /// The spinner's frame, moved on by the loop's tick while a pane works.
    pub(crate) frame: usize,
    /// Whether the files tab lists the files in temporary folders.
    pub(crate) show_scratch_files: bool,
    /// Which of the session's files the files tab lists.
    pub(crate) files_shown: Shown,
    /// The one file extension the files tab lists, by its chip's key.
    pub(crate) file_extension: Option<u64>,
    /// The entries opened by a click, by id, for each transcript.
    pub(crate) open: HashMap<PathBuf, HashSet<EntryId>>,
    /// The entries of the transcript shown, laid out.
    pub(crate) layouts: Layouts,
    /// The lines the session list moved lately, which set how far ahead of the
    /// view the entries are held.
    pub(crate) prefetch: Lead,
    /// The lines held ahead of the view, as the loop read them before the
    /// frame being drawn.
    pub(crate) ahead: usize,
    /// The pane to select once the feed lists it, by block ID.
    pub(crate) want: Option<String>,
    /// The panes the daemon last listed, before the opened panes join them.
    listed: Vec<Pane>,
    /// The sessions chosen from the search that no listed pane lists, each
    /// shown as an opened pane until a listed pane lists it.
    opened: Vec<Agent>,
    /// The block of the pane this window stands in for, when it is a
    /// stand-in: it lists that pane alone and never focuses the panes or
    /// the search.
    stand_in: Option<String>,
    /// The panes, sessions, session and results, in that order.
    scrolls: ByFocus<Scroll>,
    /// Whether the session's header is folded, which the session list's place
    /// decides. It moves by [`App::now`], the clock the loop reads at each
    /// wake.
    fold: Fold,
    /// The folded header drawn out over the list, and when the pointer last
    /// left it.
    peek: Option<Peek>,
    peek_left: Option<Instant>,
    /// How many rows the header takes unfolded, as the last frame that drew it
    /// found.
    header_rows: u16,
    /// The lists whose scroll was set since [`App::take_cleared`].
    cleared: ByFocus<bool>,
    pub(crate) drawer: Option<Drawer>,
    /// When the pointer left the drawer.
    left: Option<Instant>,
    /// When the pointer went past the window's border, while it stays there.
    outside: Option<Instant>,
    /// The screen's width as last drawn, which sets how far a move goes.
    pub(crate) cols: u16,
    /// What the pointer drags: a column's border or a scrollbar's thumb.
    pub(crate) dragging: Option<Drag>,
    /// When the app last read an event, or drew; the scrollbars fade by it.
    pub(crate) now: Instant,
    /// When each list's scrollbar was last in use.
    fades: ByFocus<Fade>,
    /// The scrollbars the last frame drew.
    tracks: Vec<Track>,
    /// The place past the held entries that the thumb is at, until the entries
    /// there arrive or the thumb goes to a place that is held.
    reaching: Option<Reaching>,
    /// How many requests for the entries around a place were sent.
    asks: u64,
    /// The row each list's thumb was drawn gliding to, once a frame has drawn
    /// its bar.
    thumbs: ByFocus<Option<Glide>>,
    /// Whether input moved a list since the last frame, which the thumb
    /// follows at once instead of gliding.
    touched: bool,
    /// The row of the thumb, in its track, that the next frame finds the place
    /// of, once the entries a page brought change the counts.
    retarget: Option<u32>,
}

impl App {
    pub(crate) fn new(here: Option<String>) -> Self {
        Self {
            panes: Vec::new(),
            pane: 0,
            view: Carry {
                select: None,
                // The panes fold to a rail that draws out under the pointer, so
                // the sessions have the width.
                focus: Focus::Session,
                arrangement: Arrangement::Rails,
                tab: Tab::Overview,
                session: 0,
                query: String::new(),
                filters: Default::default(),
                show_scratch: false,
                panes_top: 0,
                wants: [48, 60, 72],
                drawn_out: None,
            },
            back: Focus::Session,
            lead: Focus::Session,
            moved: None,
            link: Link::Connecting,
            results: Vec::new(),
            deep: false,
            read: (0, 0),
            result: 0,
            filtering: false,
            help: false,
            notice: None,
            pending_force_suspend: None,
            here,
            hover: None,
            frame: 0,
            open: HashMap::new(),
            layouts: Layouts::default(),
            prefetch: Lead::default(),
            ahead: 0,
            show_scratch_files: false,
            files_shown: Shown::All,
            file_extension: None,
            want: None,
            listed: Vec::new(),
            opened: Vec::new(),
            stand_in: None,
            scrolls: ByFocus::default(),
            fold: Fold {
                folded: false,
                at: Instant::now()
                    .checked_sub(Duration::from_secs(1))
                    .unwrap_or_else(Instant::now),
                from: 0.0,
            },
            peek: None,
            peek_left: None,
            header_rows: HEADER_ROWS,
            cleared: ByFocus::default(),
            drawer: None,
            left: None,
            outside: None,
            cols: 0,
            dragging: None,
            now: Instant::now(),
            fades: ByFocus::default(),
            tracks: Vec::new(),
            reaching: None,
            asks: 0,
            thumbs: ByFocus::default(),
            touched: false,
            retarget: None,
        }
    }

    /// A stand-in for the pane `block`: it lists that pane's sessions and
    /// nothing else.
    pub(crate) fn stand_in(block: String) -> Self {
        Self {
            here: Some(block.clone()),
            stand_in: Some(block),
            ..Self::new(None)
        }
    }

    /// Whether this window stands in for one pane instead of showing them all.
    pub(crate) const fn is_stand_in(&self) -> bool {
        self.stand_in.is_some()
    }

    /// Whether focus may go to `column`: a stand-in has no panes column and
    /// no search.
    const fn may_focus(&self, column: Focus) -> bool {
        match column {
            Focus::Panes | Focus::Search => !self.is_stand_in(),
            Focus::Sessions | Focus::Session => true,
        }
    }

    pub(crate) const fn scroll_of(&self, list: Focus) -> Scroll {
        *self.scrolls.get(list)
    }

    fn scroll_mut(&mut self, list: Focus) -> &mut Scroll {
        self.scrolls.get_mut(list)
    }

    pub(crate) fn selected(&self) -> Option<&Pane> {
        self.panes.get(self.pane)
    }

    /// The filter of `column`.
    pub(crate) fn filter(&self, column: Focus) -> &str {
        let [panes, sessions, session] = &self.view.filters;
        match column {
            Focus::Panes | Focus::Search => panes,
            Focus::Sessions => sessions,
            Focus::Session => session,
        }
    }

    /// Mutable access to the filter of `column`.
    pub(crate) fn filter_mut(&mut self, column: Focus) -> &mut String {
        let [panes, sessions, session] = &mut self.view.filters;
        match column {
            Focus::Panes | Focus::Search => panes,
            Focus::Sessions => sessions,
            Focus::Session => session,
        }
    }

    /// The desired width of `column`.
    const fn want_width(&self, column: Focus) -> u16 {
        let [panes, sessions, session] = self.view.wants;
        match column {
            Focus::Panes | Focus::Search => panes,
            Focus::Sessions => sessions,
            Focus::Session => session,
        }
    }

    /// Sets the desired width of the screen column holding `column`.
    fn set_column_want(&mut self, column: Focus, width: u16) {
        let [panes, pane, _] = &mut self.view.wants;
        match column {
            Focus::Panes | Focus::Search => *panes = width,
            Focus::Sessions | Focus::Session => *pane = width,
        }
    }

    /// The width the columns share: the screen less its margins and the
    /// divider between the columns.
    pub(crate) const fn total(&self) -> u16 {
        self.cols.saturating_sub(3)
    }

    /// The column on screen: the focused one, or the one the search covers.
    pub(crate) const fn at(&self) -> Focus {
        match self.view.focus {
            Focus::Search => self.back,
            Focus::Panes | Focus::Sessions | Focus::Session => self.view.focus,
        }
    }

    /// Records a draft refusal from the daemon so a second `s` press on the
    /// same pane confirms a forced suspend.
    pub(crate) fn note_suspend_draft(&mut self, block: String, reason: &str) {
        self.pending_force_suspend = Some(block);
        self.notice = Some(format!("{reason}; press s again to force suspend"));
    }

    pub(crate) fn carry(&self) -> Carry {
        Carry {
            select: None,
            panes_top: self.scroll_of(Focus::Panes).top,
            drawn_out: self
                .drawer
                .filter(|drawer| drawer.open)
                .map(|drawer| drawer.column),
            ..self.view.clone()
        }
    }

    /// Opens as `carry` says. Returns whether a search must run again for
    /// the carried query.
    pub(crate) fn restore(&mut self, mut carry: Carry) -> bool {
        self.want = carry.select.take();
        self.lead = match carry.focus {
            Focus::Search => self.back,
            Focus::Panes | Focus::Sessions | Focus::Session => carry.focus,
        };
        self.scroll_mut(Focus::Panes).top = carry.panes_top;
        // Out all the way, with no animation: the window it replaces showed
        // it so.
        self.drawer = carry.drawn_out.take().map(|column| Drawer {
            column,
            at: Instant::now()
                .checked_sub(Duration::from_secs(1))
                .unwrap_or_else(Instant::now),
            open: true,
        });
        carry.panes_top = 0;
        self.view = carry;
        self.view.focus == Focus::Search && !self.view.query.trim().is_empty()
    }
}

#[cfg(test)]
mod tests;
