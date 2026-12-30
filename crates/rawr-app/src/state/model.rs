//! State value types, geometry constants, and pure helper functions.

use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

use rawr_core::{
    facts::{EntryId, List},
    protocol::{Focus, Pane, Shown, Tab},
    session::Agent,
    status::Status,
};

/// Whether the app has heard from Rex.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Link {
    Connecting,
    Live,
    /// Rex could not be reached.
    Offline(String),
    /// The event stream ended; the panes shown are the last ones heard.
    Stale(String),
}

/// What an event asks the loop to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// No external action required.
    None,
    /// Close the application window.
    Quit,
    /// Resume this session: in a tab when the window floats, else here.
    Resume(Agent),
    /// Open the session's file at this place in its files, in the file's
    /// default app.
    OpenFile(usize),
    /// Narrow the files tab to the folder of the session's file at this
    /// place in its files.
    FilterFolder(usize),
    /// Show this pane in the Rex app.
    GoTo {
        /// Target Rex session ID.
        session_id: String,
        /// Target Rex block ID.
        block_id: String,
    },
    /// Suspend an idle Claude Code pane into a stand-in.
    Suspend {
        /// Target Rex block ID.
        block_id: String,
        /// Whether the user confirmed forcing past an unsent prompt draft.
        force: bool,
    },
    /// The search text changed; the loop asks the daemon for matches.
    Search,
    /// A wheel report over a list, signed in lines: the loop queues it and
    /// scrolls the list by what each frame takes.
    Wheel(Focus, i32),
}

/// A button; each does what its key does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Button {
    GoTo,
    Resume,
}

/// Something on screen that takes a click.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target {
    Pane(usize),
    Session(usize),
    Result(usize),
    /// The close mark of an opened pane, by the pane's place in the list.
    Close(usize),
    Search,
    Button(Button),
    /// A column, folded or not; a click focuses it.
    Column(Focus),
    Tab(Tab),
    /// The line that stands for a pane's untitled scratch sessions.
    Scratch,
    /// The divider of a column, which a drag moves.
    Divider(Grip),
    /// A list's scrollbar column: a press on its thumb holds it, and a press
    /// on its track pages the list.
    Bar(Focus),
    /// An entry of the prompts or the activity, which a click opens or
    /// folds, by its id in the transcript.
    Entry(EntryId),
    /// The line that stands for the files in temporary folders.
    ScratchFiles,
    /// A chip of the files tab that shows all files, the changed or the
    /// read ones.
    FileScope(Shown),
    /// A chip of the files tab that shows one file extension, by its key.
    FileExtension(u64),
    /// A file's folder in the files tab, by the file's place; a click
    /// narrows the tab to that folder.
    Folder(usize),
    /// A file of the files tab, by its place in the session's changed
    /// files and then its read ones; a click opens it in its default app.
    File(usize),
}

/// A column's movable border: the column it sizes, and where the column
/// starts, from which a drag measures the new width.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Grip {
    pub(crate) column: Focus,
    /// The column's fixed side: its left border when it grows rightwards, its
    /// right border otherwise.
    pub(crate) anchor: u16,
    pub(crate) rightward: bool,
}

/// What a drag moves, from the press that began it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Drag {
    /// A column's divider.
    Divider(Grip),
    /// A list's scrollbar thumb.
    Thumb(Held),
}

/// A scrollbar thumb held by the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) list: Focus,
    /// The row of the thumb the press took hold of, from its top.
    pub(super) grab: u32,
    /// The thumb's first row in the track, where the pointer keeps it.
    pub(crate) top: u32,
}

/// How long the drawn thumb takes to glide to a row it moves to by itself.
pub(super) const GLIDE: Duration = Duration::from_millis(100);

/// How often the loop wakes to draw the thumb on its way.
pub(super) const GLIDE_STEP: Duration = Duration::from_millis(16);

/// The row the drawn thumb of a list is gliding to, and where it started.
#[derive(Debug, Clone, Copy)]
pub(super) struct Glide {
    pub(super) from: u32,
    pub(super) to: u32,
    pub(super) since: Instant,
}

impl Glide {
    /// The row the thumb is on at `now`.
    pub(super) fn row(&self, now: Instant) -> u32 {
        let passed = now.saturating_duration_since(self.since);
        if passed >= GLIDE {
            return self.to;
        }
        let (from, to) = (i64::from(self.from), i64::from(self.to));
        let ms = i64::try_from(passed.as_millis()).unwrap_or(0);
        let step = (to - from) * ms / i64::try_from(GLIDE.as_millis()).unwrap_or(1);
        u32::try_from(from + step).unwrap_or(self.to)
    }
}

/// What a frame made of the place the scrollbar's thumb asked the view to
/// stand at, in the prompts or the activity.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Seek {
    /// A held entry covers it, and the view stands there.
    Held,
    /// No held entry covers it: it stands for the byte `at` of the
    /// transcript, and the view stays where it was.
    Past(List, u64),
}

/// The newest place in the session that the thumb moved to and no held entry
/// covers, and the request for the entries at the place before it, if one is
/// out.
#[derive(Debug, Clone)]
pub(super) struct Reaching {
    pub(super) list: List,
    /// The byte of the transcript the newest place stands for, or `None` once
    /// the thumb is back on held entries, which leaves only the request out.
    pub(super) at: Option<u64>,
    /// Where the pointer keeps the thumb, in rows of its track, at that place.
    pub(super) top: u32,
    /// The transcript the place is in: the one the frame found it in.
    pub(super) path: PathBuf,
    /// The request out for the entries around a place: its number, the epoch
    /// of the held entries when it was sent, and the byte it asked for.
    pub(super) ask: Option<(u64, u64, u64)>,
}

/// A folded column drawn out over the others while the pointer is on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Drawer {
    pub(crate) column: Focus,
    /// When it started opening or closing.
    pub(super) at: Instant,
    pub(super) open: bool,
}

/// Whether the session header is folded to one row, and where its slide began.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fold {
    pub(super) folded: bool,
    pub(super) at: Instant,
    /// How far it was folded when the slide began, from 0 to 1.
    pub(super) from: f32,
}

/// The folded session header drawn out over the list.
#[derive(Debug, Clone, Copy)]
pub(super) struct Peek {
    /// When it started opening or closing.
    pub(super) at: Instant,
    pub(super) open: bool,
}

/// How many rows the session header takes before a frame has drawn it.
pub(super) const HEADER_ROWS: u16 = 9;

/// A move of focus on screen: the column it left, the widths the columns
/// had then, and when.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Move {
    pub(crate) was: Focus,
    pub(super) from: [u16; 2],
    pub(super) at: Instant,
}

/// What lies under the pointer, as the last frame drew it.
#[derive(Debug, Clone, Copy, Default)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each flag says whether the pointer is in one place the last frame drew"
)]
pub(crate) struct Under {
    pub(crate) target: Option<Target>,
    /// The list the wheel scrolls there.
    pub(crate) list: Option<Focus>,
    /// The folded column there.
    pub(crate) rail: Option<Focus>,
    /// Whether the pointer is where it keeps the drawer out.
    pub(crate) keep: bool,
    /// Whether the pointer is over the rail the drawer comes out of.
    pub(crate) on_rail: bool,
    /// Whether the pointer is on the row of the folded header.
    pub(crate) fold: bool,
    /// Whether the pointer is where it keeps the folded header out.
    pub(crate) peek: bool,
    /// The screen's width and height.
    pub(crate) size: (u16, u16),
}

/// A folded column's width.
pub(crate) const RAIL: u16 = 5;

/// The narrowest a column draws in full; narrower, it draws as a rail.
pub(crate) const FULL: u16 = 28;

/// How soon after a drawer starts to shut the pointer may come back into
/// it and have it open again.
pub(super) const GRACE: Duration = Duration::from_millis(200);

/// How long the pointer may stay past the window's border before the drawer
/// shuts, so a pointer that slips out and back keeps it.
pub(super) const AWAY: Duration = Duration::from_millis(600);

/// How fast a column's border moves on screen, in columns a second, so a
/// long move and a short one go at the same speed.
const SPEED: f32 = 320.0;

/// How long the session header takes to fold, unfold or slide out: the
/// shortest span a move takes, so the header gets out of the way quickly,
/// the same at any window size.
pub(super) const FOLD: Duration = Duration::from_millis(70);

/// How long a move of `columns` takes: at [`SPEED`], kept between a
/// glance and a quarter second.
pub(super) fn span(columns: u16) -> Duration {
    Duration::from_secs_f32(f32::from(columns) / SPEED)
        .clamp(Duration::from_millis(70), Duration::from_millis(240))
}

/// `elapsed` of `span`, from 0 to 1, eased out.
pub(super) fn eased(elapsed: Duration, span: Duration) -> (f32, f32) {
    let t = (elapsed.as_secs_f32() / span.as_secs_f32()).min(1.0);
    (t, 1.0 - (1.0 - t).powi(3))
}

/// The rounded `u16` sitting `t` of the way from `from` to `to`.
pub(crate) fn interpolate_u16(from: u16, to: u16, t: f32) -> u16 {
    #[expect(
        clippy::as_conversions,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        reason = "the value is rounded and floored at zero, and lies between two u16 values"
    )]
    let value = (f32::from(to) - f32::from(from))
        .mul_add(t, f32::from(from))
        .round()
        .max(0.0) as u16;
    value
}

/// The panes take the width they want when they lead and the pane the
/// rest, when that is enough to draw in full; otherwise the panes fold to
/// a rail.
pub(crate) fn widths(lead: Focus, total: u16, wants: [u16; 3]) -> [u16; 2] {
    if lead.column() == 0 {
        let want = wants[0].min(total.saturating_sub(RAIL));
        let rest = total.saturating_sub(want);
        if rest >= FULL {
            return [want, rest];
        }
        return [total.saturating_sub(RAIL), RAIL];
    }
    [RAIL, total.saturating_sub(RAIL)]
}

/// The narrowest a column may be dragged.
pub(crate) const NARROWEST: u16 = 28;

/// How many lines one wheel notch moves a list.
pub(super) const WHEEL: i16 = 2;

/// How far a list is scrolled: the first of its lines on screen. Keys move
/// the selection and the list follows it; the wheel moves the list alone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Scroll {
    pub(crate) top: u16,
    /// Whether the next frame brings the selection into view.
    pub(crate) follow: bool,
    /// For the prompts and the activity: the entry the first line on screen
    /// belongs to, and how far into it. The view finds the line again by it, so
    /// entries that arrive above it move nothing on screen. `None` shows `top`,
    /// which is the newest entry first while it is 0.
    pub(crate) anchor: Option<Anchor>,
    /// For the prompts and the activity: where the scrollbar's thumb asks the
    /// view to stand, in the lines of the bar, which count the entries not
    /// held. The next frame finds the line it stands for, and the view stays
    /// where it is until then.
    pub(crate) seek: Option<usize>,
}

/// A place in a list of entries: a line within an entry, and how many lines
/// the wheel has moved it since a frame placed it. The sum may lie outside the
/// entry, before its first line or after its last, which is how a scroll
/// reaches the entries around it before the next frame places it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Anchor {
    pub(crate) id: EntryId,
    pub(crate) line: i32,
    pub(crate) moved: i32,
}

/// One value per scrollable list (`Panes`, `Sessions`, `Session`, `Search`).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ByFocus<T> {
    panes: T,
    sessions: T,
    session: T,
    search: T,
}

impl<T> ByFocus<T> {
    pub(crate) const fn get(&self, list: Focus) -> &T {
        match list {
            Focus::Panes => &self.panes,
            Focus::Sessions => &self.sessions,
            Focus::Session => &self.session,
            Focus::Search => &self.search,
        }
    }

    pub(crate) fn get_mut(&mut self, list: Focus) -> &mut T {
        match list {
            Focus::Panes => &mut self.panes,
            Focus::Sessions => &mut self.sessions,
            Focus::Session => &mut self.session,
            Focus::Search => &mut self.search,
        }
    }

    pub(crate) const fn as_refs(&self) -> [&T; 4] {
        [&self.panes, &self.sessions, &self.session, &self.search]
    }

    pub(crate) fn as_muts(&mut self) -> [&mut T; 4] {
        [
            &mut self.panes,
            &mut self.sessions,
            &mut self.session,
            &mut self.search,
        ]
    }
}

/// Where panes go in the list: the ones that need the user first.
pub(crate) const fn rank(status: Status) -> u8 {
    match status {
        Status::NeedsPermission | Status::NeedsAnswer | Status::NeedsLogin | Status::NeedsInput => {
            0
        }
        Status::Failed => 1,
        Status::Done => 2,
        Status::Working => 3,
        Status::Idle => 4,
        Status::Stopped => 5,
    }
}

/// Whether `text` holds `filter`, ignoring case; an empty filter holds all.
pub(crate) fn passes(filter: &str, text: &str) -> bool {
    filter.is_empty() || text.to_lowercase().contains(&filter.to_lowercase())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum HeaderFold {
    Folded,
    Expanded,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PeekDirection {
    Open,
    Close,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum PointerPlace {
    Border,
    Inside,
}

/// The row `by` places from `at` in `rows`, kept inside the list.
pub(super) fn moved_in(rows: &[usize], at: usize, by: isize) -> Option<usize> {
    let place = rows.iter().position(|row| *row == at).unwrap_or(0);
    let next = place
        .saturating_add_signed(by)
        .min(rows.len().checked_sub(1)?);
    rows.get(next).copied()
}

/// A pane's session positions, each with whether it is a scratch one.
pub(super) type Listed = Vec<(usize, bool)>;

/// How long ago a pane's newest session was active; a pane with no age
/// sorts last.
pub(super) fn newest(pane: &Pane) -> Duration {
    pane.sessions
        .first()
        .and_then(|(agent, _)| agent.idle)
        .unwrap_or(Duration::MAX)
}

/// The block ID of the opened pane for `session_id`.
pub(super) fn opened_block(session_id: &str) -> String {
    format!("opened:{session_id}")
}

/// The opened pane for a session no daemon pane lists.
pub(super) fn opened_pane(agent: &Agent) -> Pane {
    Pane {
        session_id: String::new(),
        block_id: opened_block(&agent.session_id),
        name: agent.title.clone(),
        status: Status::Stopped,
        tab: String::new(),
        progress: None,
        msg: None,
        sessions: vec![(agent.clone(), false)],
        closed: true,
        opened: true,
    }
}

/// Whether `pane` lists the session `session_id`.
pub(super) fn lists(pane: &Pane, session_id: &str) -> bool {
    session_in(pane, session_id).is_some()
}

/// Where `pane` lists the session `session_id`.
pub(super) fn session_in(pane: &Pane, session_id: &str) -> Option<usize> {
    pane.sessions
        .iter()
        .position(|(agent, _)| agent.session_id == session_id)
}
