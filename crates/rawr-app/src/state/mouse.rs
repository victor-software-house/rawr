//! Mouse pointer handling, click dispatch, and window blur cleanup.

use std::mem;

use ratatui::crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
use rawr_core::protocol::Focus;

use super::App;
use super::model::{
    Action, Button, Drag, NARROWEST, PeekDirection, PointerPlace, Target, Under, WHEEL, slot,
};

impl App {
    /// Handles a mouse report; `under` is what the last frame drew under
    /// the pointer.
    pub(crate) fn on_mouse(&mut self, mouse: MouseEvent, under: Under) -> Action {
        if self.help {
            if matches!(mouse.kind, MouseEventKind::Down(_)) {
                self.help = false;
            }
            return Action::None;
        }
        if mouse.kind != MouseEventKind::Moved {
            self.touched = true;
        }
        match mouse.kind {
            MouseEventKind::Moved => {
                // Rex goes on reporting while the pointer is outside the pane,
                // in its padding or beyond, with the position clamped to the
                // outermost cells. A report there may be the pointer outside,
                // so the outermost ring never hovers.
                let (width, height) = under.size;
                let place = if mouse.column == 0
                    || mouse.row == 0
                    || mouse.column + 1 >= width
                    || mouse.row + 1 >= height
                {
                    PointerPlace::Border
                } else {
                    PointerPlace::Inside
                };
                // Motion with no button held is a release the pointer's report
                // lost, which would leave the thumb held and paging paused.
                self.let_go();
                self.hover_over(match place {
                    PointerPlace::Border => None,
                    PointerPlace::Inside => under.target,
                });
                // A folded column draws out while the pointer is on it, and
                // goes back when the pointer leaves it.
                if self.focus != Focus::Search {
                    self.follow_pointer(place, under);
                }
                Action::None
            }
            MouseEventKind::Drag(MouseButton::Left) => {
                match self.dragging {
                    Some(Drag::Divider(grip)) => {
                        let wide = if grip.rightward {
                            mouse.column.saturating_sub(grip.anchor) + 1
                        } else {
                            grip.anchor.saturating_sub(mouse.column)
                        };
                        self.wants[grip.column.column()] = wide.max(NARROWEST);
                        // A drag follows the pointer, with nothing easing.
                        self.moved = None;
                    }
                    // Only the row counts: the pointer may leave the column.
                    Some(Drag::Thumb(held)) => self.drag_thumb(held, mouse.row),
                    None => {}
                }
                Action::None
            }
            MouseEventKind::ScrollDown | MouseEventKind::ScrollUp => {
                let by: i16 = if mouse.kind == MouseEventKind::ScrollDown {
                    1
                } else {
                    -1
                };
                under.list.map_or(Action::None, |list| {
                    Action::Wheel(list, i32::from(by.saturating_mul(WHEEL)))
                })
            }
            MouseEventKind::Down(MouseButton::Left) => {
                self.notice = None;
                match under.target {
                    // The bar needs the row pressed, which a click does not
                    // carry.
                    Some(Target::Bar(list)) => {
                        self.press_bar(list, mouse.row);
                        Action::None
                    }
                    Some(target) => self.click(target),
                    None => Action::None,
                }
            }
            MouseEventKind::Up(_) => {
                self.let_go();
                self.hover_over(under.target);
                Action::None
            }
            MouseEventKind::Down(_)
            | MouseEventKind::Drag(_)
            | MouseEventKind::ScrollLeft
            | MouseEventKind::ScrollRight => Action::None,
        }
    }

    /// Ends a drag of a thumb or a border, as a release does: the bar fades
    /// from now, and a place that waits for its entries is asked.
    fn let_go(&mut self) {
        if let Some(Drag::Thumb(held)) = self.dragging {
            self.fades[slot(held.list)].touch(self.now);
        }
        self.dragging = None;
    }

    /// The pointer is now over `target`. The bar's last moment of use is the
    /// pointer leaving it, so it starts to fade there.
    fn hover_over(&mut self, target: Option<Target>) {
        let was = mem::replace(&mut self.hover, target);
        if let Some(Target::Bar(list)) = was
            && was != target
        {
            self.fades[slot(list)].touch(self.now);
        }
    }

    fn click(&mut self, target: Target) -> Action {
        match target {
            Target::Pane(index) => {
                let here = self.focus == Focus::Panes || self.out(Focus::Panes);
                if here && self.pane == index {
                    return self.go_to();
                }
                // A pick in the drawer leaves focus where it was.
                if !self.out(Focus::Panes) {
                    self.focus_here(Focus::Panes);
                }
                self.pane = index;
                self.session = self.first_session();
                self.reset_scroll(Focus::Sessions);
                self.reset_scroll(Focus::Session);
                Action::None
            }
            Target::Session(index) => {
                let here = self.focus == Focus::Sessions || self.out(Focus::Sessions);
                if here && self.session == index {
                    self.focus_here(Focus::Session);
                    return Action::None;
                }
                if !self.out(Focus::Sessions) {
                    self.focus_here(Focus::Sessions);
                }
                self.session = index;
                self.reset_scroll(Focus::Session);
                Action::None
            }
            Target::Result(index) => {
                self.result = index;
                self.choose()
            }
            Target::Close(index) => {
                self.close_opened(index);
                Action::None
            }
            Target::Search => {
                if self.is_stand_in() {
                    return Action::None;
                }
                if self.focus != Focus::Search {
                    self.back = self.focus;
                    self.focus = Focus::Search;
                }
                Action::Search
            }
            Target::Column(column) => {
                self.focus_on(column);
                Action::None
            }
            Target::Tab(tab) => {
                self.focus_here(Focus::Session);
                self.tab = tab;
                self.reset_scroll(Focus::Session);
                Action::None
            }
            Target::Button(Button::GoTo) => self.go_to(),
            Target::Button(Button::Resume) => self.resume(),
            Target::Scratch => {
                self.show_scratch = !self.show_scratch;
                self.keep_visible();
                Action::None
            }
            Target::Divider(grip) => {
                self.dragging = Some(Drag::Divider(grip));
                Action::None
            }
            // A press on a bar is taken in [`App::on_mouse`].
            Target::Bar(_) => Action::None,
            Target::Entry(id) => {
                // The entry belongs to the session drawn when it was clicked.
                let transcript = self.current().map(|agent| agent.transcript.clone());
                self.focus_here(Focus::Session);
                if let Some(transcript) = transcript {
                    let open = self.open.entry(transcript).or_default();
                    if !open.remove(&id) {
                        open.insert(id);
                    }
                }
                Action::None
            }
            Target::File(index) => Action::OpenFile(index),
            Target::FileScope(shown) => {
                self.focus_here(Focus::Session);
                self.files_shown = shown;
                Action::None
            }
            Target::FileExtension(key) => {
                self.focus_here(Focus::Session);
                self.file_extension = (self.file_extension != Some(key)).then_some(key);
                Action::None
            }
            Target::Folder(index) => Action::FilterFolder(index),
            Target::ScratchFiles => {
                self.focus_here(Focus::Session);
                self.show_scratch_files = !self.show_scratch_files;
                Action::None
            }
        }
    }

    /// The window lost focus: nothing is hovered.
    pub(crate) fn on_blur(&mut self) {
        self.hover_over(None);
        self.draw_out(None);
        self.peek_out(PeekDirection::Close);
        // The release of a thumb held when focus went may never come: let go
        // of it as a release does, so a place waiting for its entries is asked.
        if let Some(Drag::Thumb(held)) = self.dragging {
            self.fades[slot(held.list)].touch(self.now);
            self.dragging = None;
        }
    }
}
