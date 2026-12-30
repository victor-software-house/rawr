//! List scrolling, scrollbar thumb drags, seek jumps, and fade timers.

use std::{mem, path::Path, time::Instant};

use rawr_core::{
    facts::{EntryId, List},
    protocol::{Focus, Tab, ToDaemon},
};

use super::{
    App,
    model::{
        Anchor, Drag, GLIDE_STEP, Glide, HeaderFold, Held, Reaching, Scroll, Seek, Target, WHEEL,
    },
};
use crate::{
    history::PAGE,
    scrollbar::{self, Highlight, Press, Shade, Track},
};

impl App {
    /// Keeps where the last frame scrolled each list to.
    pub(crate) fn settle(&mut self, tops: &[(Focus, u16)], anchor: Option<Anchor>, bars: &[Track]) {
        self.tracks = bars.to_vec();
        self.glide_thumbs();
        for (list, top) in tops {
            *self.scroll_mut(*list) = Scroll {
                top: *top,
                follow: false,
                anchor: None,
                seek: None,
            };
        }
        // The header folds while the session list is off its top. A folded
        // header whose list fits the room folding gave it stays folded: that
        // top is only the room clamping the list, and unfolding would take
        // the room away again.
        if let Some((_, top)) = tops.iter().find(|(list, _)| *list == Focus::Session) {
            let fits = !bars.iter().any(|track| track.list == Focus::Session);
            let target = if *top > 0 || (self.fold.folded && fits) {
                HeaderFold::Folded
            } else {
                HeaderFold::Expanded
            };
            self.fold_to(target);
        }
        // A header that has slid back has nothing left to draw.
        if self.peek.is_some_and(|peek| !peek.open) && self.peeked().is_none() {
            self.peek = None;
        }
        // Only a frame that drew the session list knows where it stands.
        if tops.iter().any(|(list, _)| *list == Focus::Session) {
            self.scroll_mut(Focus::Session).anchor = anchor;
        } else {
            // A frame that drew no session has no place to find, so a drag
            // report waiting for one would wait for ever.
            self.scroll_mut(Focus::Session).seek = None;
        }
        // The counts changed under the thumb the pointer holds: where it
        // stands now stands for a place the next frame finds.
        if let Some(top) = self.retarget.take()
            && let Some(track) = self.track(Focus::Session)
        {
            let top = self.held_thumb(Focus::Session).unwrap_or(top);
            self.put_offset(
                Focus::Session,
                track.geometry.offset_for_top(i64::from(top)),
            );
        }
    }

    /// Notes the row each thumb stands on in the frame just drawn. One that
    /// moved with no input glides there from where it was drawn; one that
    /// input moved, or the pointer holds, is there at once.
    fn glide_thumbs(&mut self) {
        let touched = mem::take(&mut self.touched);
        let now = self.now;
        for list in Focus::LISTS {
            let target = self.track(list).map(|track| track.geometry.thumb().0);
            let held = self.held_thumb(list).is_some();
            let before = *self.thumbs.get(list);
            *self.thumbs.get_mut(list) = target.map(|to| match before {
                Some(glide) if glide.to == to => glide,
                Some(glide) if !touched && !held => Glide {
                    from: glide.row(now),
                    to,
                    since: now,
                },
                _ => Glide {
                    from: to,
                    to,
                    since: now,
                },
            });
        }
    }

    /// The row the thumb of `list`, which stands on row `target` of its
    /// track, is drawn on at `now`: under the pointer while it holds it, at
    /// once where input moved it, else gliding to it.
    pub(crate) fn thumb_row(&self, list: Focus, target: u32, now: Instant) -> u32 {
        if let Some(top) = self.held_thumb(list) {
            return top;
        }
        match *self.thumbs.get(list) {
            // Input that left this thumb where it was does not stop its glide.
            Some(glide) if glide.to == target || !self.touched => glide.row(now),
            Some(_) | None => target,
        }
    }

    /// The row each thumb is drawn on at `now`, in the order of
    /// [`Focus::LISTS`].
    pub(crate) fn thumb_rows(&self, now: Instant) -> [u32; 4] {
        Focus::LISTS.map(|list| {
            let target = self.track(list).map_or(0, |track| track.geometry.thumb().0);
            self.thumb_row(list, target, now)
        })
    }

    /// Puts `list` back at its top, and drops the wheel reports waiting to
    /// scroll it.
    pub(super) fn reset_scroll(&mut self, list: Focus) {
        // The place the thumb was going to is in the session left behind.
        if list == Focus::Session {
            self.reaching = None;
            self.fold_to(HeaderFold::Expanded);
        }
        self.put_scroll(list, Scroll::default());
    }

    /// Sets how far `list` is scrolled to something other than where the
    /// wheel left it, so the wheel reports waiting for it are stale.
    pub(super) fn put_scroll(&mut self, list: Focus, scroll: Scroll) {
        *self.scroll_mut(list) = scroll;
        *self.cleared.get_mut(list) = true;
    }

    /// The lists whose scroll was set since the last call, other than by the
    /// wheel.
    pub(crate) fn take_cleared(&mut self) -> Vec<Focus> {
        Focus::LISTS
            .into_iter()
            .filter(|list| mem::take(self.cleared.get_mut(*list)))
            .collect()
    }

    /// Moves `list` by `by` notches of the wheel, leaving its selection where
    /// it is. The next frame clamps it to the list.
    pub(super) fn scroll(&mut self, list: Focus, by: i16) {
        self.scroll_lines(list, i64::from(by.saturating_mul(WHEEL)));
    }

    /// Moves `list` by `lines`, leaving its selection where it is. The next
    /// frame clamps it to the list.
    pub(crate) fn scroll_lines(&mut self, list: Focus, lines: i64) {
        self.touched = true;
        self.fades.get_mut(list).touch(self.now);
        if list == Focus::Session {
            self.prefetch.scrolled(lines, Instant::now());
        }
        let scroll = self.scroll_mut(list);
        if let Some(anchor) = &mut scroll.anchor {
            let lines = i32::try_from(lines).unwrap_or(if lines < 0 { i32::MIN } else { i32::MAX });
            anchor.moved = anchor.moved.saturating_add(lines);
        } else {
            let lines = i16::try_from(lines).unwrap_or(if lines < 0 { i16::MIN } else { i16::MAX });
            scroll.top = scroll.top.saturating_add_signed(lines);
        }
        scroll.follow = false;
    }

    /// A press on the scrollbar of `list`, on screen row `row`: on its thumb
    /// it takes hold of it, and on its track it pages the list toward the
    /// press, a view's height.
    pub(super) fn press_bar(&mut self, list: Focus, row: u16) {
        // A track with no thumb has nothing to press.
        let Some((track, thumb)) = self
            .track(list)
            .map(|track| (track, track.geometry.thumb()))
            .filter(|(_, (_, size))| *size > 0)
        else {
            return;
        };
        self.fades.get_mut(list).touch(self.now);
        match scrollbar::press(thumb, u32::from(row.saturating_sub(track.area.y))) {
            Press::Thumb { grab } => {
                self.dragging = Some(Drag::Thumb(Held {
                    list,
                    grab,
                    top: thumb.0,
                }));
            }
            Press::Track { above } => {
                let page = i64::from(track.area.height);
                self.scroll_lines(list, if above { -page } else { page });
                // The wheel reports waiting for the list move it from where it
                // was.
                *self.cleared.get_mut(list) = true;
            }
        }
    }

    /// The pointer, held on a thumb, is now on screen row `row`: the thumb
    /// follows it, keeping the row that was grabbed under it, and the list
    /// goes where the thumb stands.
    pub(super) fn drag_thumb(&mut self, held: Held, row: u16) {
        let Some(track) = self.track(held.list) else {
            self.dragging = None;
            return;
        };
        let geometry = track.geometry;
        let pointer = i64::from(row) - i64::from(track.area.y) - i64::from(held.grab);
        let room = i64::from(geometry.visible.saturating_sub(geometry.thumb().1));
        self.dragging = Some(Drag::Thumb(Held {
            top: u32::try_from(pointer.clamp(0, room)).unwrap_or(0),
            ..held
        }));
        self.fades.get_mut(held.list).touch(self.now);
        self.put_offset(held.list, geometry.offset_for_top(pointer));
    }

    /// Puts the first line in view of `list` at `offset` lines of its bar,
    /// as no wheel report did, so the reports waiting for it are stale.
    fn put_offset(&mut self, list: Focus, offset: u32) {
        let was = self.scroll_of(list);
        let scroll = if list == Focus::Session
            && matches!(self.view.tab, Tab::Prompts | Tab::Activity)
        {
            // The bar counts entries that are not held, so the next frame finds
            // the line among the held ones. Until then the view stays.
            Scroll {
                seek: Some(usize::try_from(offset).unwrap_or(usize::MAX)),
                follow: false,
                ..was
            }
        } else {
            Scroll {
                top: u16::try_from(offset).unwrap_or(u16::MAX),
                follow: false,
                anchor: None,
                seek: None,
            }
        };
        self.put_scroll(list, scroll);
    }

    /// What the last frame made of the thumb's place, when it had one to find.
    /// A place no held entry covers is the one to ask for next, with a request
    /// for an older one still out.
    pub(crate) fn found_seek(&mut self, seek: Option<Seek>) {
        match seek {
            Some(Seek::Held) => {
                // A request out is still answered, and the answer joins the
                // entries without moving the view.
                if let Some(reaching) = &mut self.reaching {
                    reaching.at = None;
                }
                if self
                    .reaching
                    .as_ref()
                    .is_some_and(|reaching| reaching.ask.is_none())
                {
                    self.reaching = None;
                }
            }
            Some(Seek::Past(list, at)) => {
                let top = self.held_thumb(Focus::Session);
                let path = self.current().map(|agent| agent.transcript.clone());
                match (&mut self.reaching, path) {
                    (Some(reaching), Some(path))
                        if reaching.path == path && reaching.list == list =>
                    {
                        reaching.at = Some(at);
                        reaching.top = top.unwrap_or(reaching.top);
                    }
                    (_, Some(path)) => {
                        self.reaching = Some(Reaching {
                            list,
                            at: Some(at),
                            top: top.unwrap_or(0),
                            path,
                            ask: None,
                        });
                    }
                    (_, None) => self.reaching = None,
                }
            }
            None => {}
        }
    }

    /// The request to send now: the newest place no held entry covers, when
    /// none is out, the thumb having moved on to it or let go of it. `epoch`
    /// gives the generation of the held entries of a list of a transcript,
    /// which an answer must still be in.
    pub(crate) fn take_jump(&mut self, epoch: impl FnOnce(List, &Path) -> u64) -> Option<ToDaemon> {
        // A drag report not yet drawn may put the thumb somewhere else.
        let pending = self.scroll_of(Focus::Session).seek.is_some();
        let reaching = self.reaching.as_mut()?;
        let at = reaching.at?;
        if reaching.ask.is_some() || pending {
            return None;
        }
        self.asks += 1;
        reaching.ask = Some((self.asks, epoch(reaching.list, &reaching.path), at));
        Some(ToDaemon::Around {
            path: reaching.path.clone(),
            list: reaching.list,
            at,
            count: PAGE,
            ask: self.asks,
        })
    }

    /// When the loop must wake for a place that waits to be asked: now, unless
    /// a request is out, or a drag report waits to be drawn, whose frame comes
    /// next and may move the thumb.
    pub(crate) fn jump_wake(&self) -> Option<Instant> {
        let reaching = self.reaching.as_ref()?;
        (reaching.at.is_some()
            && reaching.ask.is_none()
            && self.scroll_of(Focus::Session).seek.is_none())
        .then_some(self.now)
    }

    /// Whether a drag report waits for the frame that finds its place.
    pub(crate) fn seeking(&self) -> bool {
        self.scroll_of(Focus::Session).seek.is_some()
    }

    /// Whether the answer `ask` about `list` of the transcript at `path`,
    /// read in `epoch`, is to the request the window is waiting for.
    pub(crate) fn expects(&self, path: &Path, list: List, ask: u64, epoch: u64) -> bool {
        self.reaching.as_ref().is_some_and(|reaching| {
            reaching.path == path
                && reaching.list == list
                && reaching
                    .ask
                    .is_some_and(|(sent, read, _)| (sent, read) == (ask, epoch))
        })
    }

    /// Whether the answer `ask` about `list` of the transcript at `path` is to
    /// the request the window is waiting for, whatever generation of the held
    /// entries it was read in.
    pub(crate) fn awaits(&self, path: &Path, list: List, ask: u64) -> bool {
        self.reaching.as_ref().is_some_and(|reaching| {
            reaching.path == path
                && reaching.list == list
                && reaching.ask.is_some_and(|(sent, _, _)| sent == ask)
        })
    }

    /// Whether the answer `ask` is the one to land, read in `epoch`, the
    /// generation of the entries the window holds for `path`, when it holds
    /// any. An answer the window waits for and cannot land gives up the place,
    /// so no page stays held back for it.
    pub(crate) fn answered(
        &mut self,
        path: &Path,
        list: List,
        ask: u64,
        epoch: Option<u64>,
    ) -> bool {
        if epoch.is_some_and(|epoch| self.expects(path, list, ask, epoch)) {
            return true;
        }
        if self.awaits(path, list, ask) {
            self.drop_jump();
        }
        false
    }

    /// The entries around the place have arrived, `fresh` of them not held
    /// before: the view stands at `place`, the entry nearest it, with its first
    /// line on top. Entries all held already show nothing the view does not, so
    /// it stays where it is.
    pub(crate) fn arrive(&mut self, place: EntryId, fresh: usize) {
        let reaching = self.reaching.take();
        // The thumb went on to another place while the page was on its way:
        // the next frame finds where it stands now, and the place is asked for
        // if no held entry covers it.
        self.retarget = reaching
            .as_ref()
            .and_then(|reaching| {
                let (_, _, asked) = reaching.ask?;
                reaching.at.filter(|at| *at != asked).map(|_| reaching.top)
            })
            .or(self.retarget);
        // The thumb came back to held entries, which the view stands at.
        let covered = reaching.is_some_and(|reaching| reaching.at.is_none());
        if fresh == 0 || covered {
            return;
        }
        self.put_scroll(
            Focus::Session,
            Scroll {
                top: 0,
                follow: false,
                anchor: Some(Anchor {
                    id: place,
                    line: 0,
                    moved: 0,
                }),
                seek: None,
            },
        );
    }

    /// The entries around the place are not coming: the view stays.
    pub(crate) fn drop_jump(&mut self) {
        self.reaching = None;
        self.retarget = None;
    }

    /// Whether the view is held where it is for a jump, or while the thumb is
    /// held on the session, so no page is asked for in the meantime.
    pub(crate) fn holds_view(&self) -> bool {
        self.reaching.is_some()
            || self.retarget.is_some()
            || self.seeking()
            || self.held_thumb(Focus::Session).is_some()
    }

    /// The scrollbar of `list` as the last frame drew it.
    fn track(&self, list: Focus) -> Option<Track> {
        self.tracks.iter().find(|track| track.list == list).copied()
    }

    /// Where the pointer keeps the thumb of `list`, in rows of its track, while
    /// it holds it.
    pub(crate) fn held_thumb(&self, list: Focus) -> Option<u32> {
        match self.dragging {
            Some(Drag::Thumb(held)) if held.list == list => Some(held.top),
            Some(Drag::Thumb(_) | Drag::Divider(_)) | None => None,
        }
    }

    /// How the scrollbar of `list` draws at `now`.
    pub(crate) fn bar_shade(&self, list: Focus, now: Instant) -> Shade {
        self.fades.get(list).shade(now, self.bar_highlight(list))
    }

    /// Whether the pointer is on the scrollbar of `list` or holds its thumb.
    fn bar_highlight(&self, list: Focus) -> Highlight {
        if self.hover == Some(Target::Bar(list)) || self.held_thumb(list).is_some() {
            Highlight::Lit
        } else {
            Highlight::Unlit
        }
    }

    /// How every scrollbar draws at `now`, in the order of [`Focus::LISTS`].
    pub(crate) fn bar_shades(&self, now: Instant) -> [Shade; 4] {
        Focus::LISTS.map(|list| self.bar_shade(list, now))
    }

    /// When a scrollbar next draws differently with no event: where its hold
    /// ends, then each step of its fade.
    pub(crate) fn bars_wake(&self) -> Option<Instant> {
        let gliding = self
            .thumbs
            .as_refs()
            .into_iter()
            .flatten()
            .any(|glide| glide.row(self.now) != glide.to)
            .then(|| self.now + GLIDE_STEP);
        Focus::LISTS
            .into_iter()
            .filter_map(|list| {
                self.fades
                    .get(list)
                    .next_change(self.now, self.bar_highlight(list))
            })
            .chain(gliding)
            .min()
    }
}
