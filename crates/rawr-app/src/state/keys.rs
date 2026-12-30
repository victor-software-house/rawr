//! Keyboard navigation, filtering, paste, and search state transitions.

use std::collections::HashSet;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use rawr_core::{
    catalog::Hit,
    protocol::{Arrangement, Focus, Tab},
};

use super::{
    App,
    model::{Action, Scroll, moved_in, opened_block},
};

impl App {
    #[expect(
        clippy::too_many_lines,
        reason = "one match over every key the app reads"
    )]
    pub(crate) fn on_key(&mut self, key: KeyEvent) -> Action {
        if key.kind == KeyEventKind::Release {
            return Action::None;
        }
        self.touched = true;
        self.notice = None;
        if key.code != KeyCode::Char('s') {
            self.pending_force_suspend = None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match (ctrl, key.code) {
            (true, KeyCode::Char('c')) => Action::Quit,
            (true, KeyCode::Char('l')) => {
                self.view.arrangement = match self.view.arrangement {
                    Arrangement::Rails => Arrangement::Single,
                    Arrangement::Single => Arrangement::Rails,
                };
                self.start_move(self.view.focus);
                Action::None
            }
            (true, KeyCode::Char('f')) => {
                if self.is_stand_in() {
                    Action::None
                } else {
                    if self.view.focus != Focus::Search {
                        self.back = self.view.focus;
                        self.view.focus = Focus::Search;
                    }
                    Action::Search
                }
            }
            _ => match (self.help, self.view.focus == Focus::Search, self.filtering) {
                (true, _, _) => {
                    self.help = false;
                    Action::None
                }
                (false, true, _) => self.on_search_key(key),
                (false, false, true) => self.on_filter_key(key),
                (false, false, false) => match key.code {
                    KeyCode::Char('q') => Action::Quit,
                    KeyCode::Esc => {
                        let focus = self.view.focus;
                        if !self.filter(focus).is_empty() {
                            self.filter_mut(focus).clear();
                            Action::None
                        } else if focus == Focus::Panes || self.is_stand_in() {
                            Action::Quit
                        } else {
                            self.focus_on(Focus::Panes);
                            Action::None
                        }
                    }
                    KeyCode::Char('?') => {
                        self.help = true;
                        Action::None
                    }
                    KeyCode::Char('/') => {
                        self.filtering = true;
                        Action::None
                    }
                    KeyCode::Tab | KeyCode::BackTab => {
                        // Through the panes, the pane's sessions when it lists
                        // them, and the session.
                        let order: Vec<Focus> = [Focus::Panes, Focus::Sessions, Focus::Session]
                            .into_iter()
                            .filter(|focus| self.may_focus(*focus))
                            .filter(|focus| *focus != Focus::Sessions || self.lists_sessions())
                            .collect();
                        let at = order
                            .iter()
                            .position(|focus| *focus == self.view.focus)
                            .unwrap_or(0);
                        let by = if key.code == KeyCode::Tab { 1 } else { order.len() - 1 };
                        if let Some(&next) = order.get((at + by) % order.len()) {
                            self.focus_on(next);
                        }
                        Action::None
                    }
                    // In the session, the arrows walk its tabs; past the first
                    // one, they go back to the panes.
                    KeyCode::Right | KeyCode::Char('l') if self.view.focus == Focus::Session => {
                        if self.view.tab != Tab::Files {
                            self.view.tab = self.view.tab.shift(1);
                            self.reset_scroll(Focus::Session);
                        }
                        Action::None
                    }
                    KeyCode::Left | KeyCode::Char('h')
                        if self.view.focus == Focus::Session && self.view.tab != Tab::Overview =>
                    {
                        self.view.tab = self.view.tab.shift(-1);
                        self.reset_scroll(Focus::Session);
                        Action::None
                    }
                    KeyCode::Char('2' | '3' | 'l') | KeyCode::Right => {
                        self.focus_on(Focus::Session);
                        Action::None
                    }
                    KeyCode::Char('1' | 'h') | KeyCode::Left | KeyCode::Backspace => {
                        self.focus_on(Focus::Panes);
                        Action::None
                    }
                    KeyCode::Char(']') if self.view.focus == Focus::Session => {
                        self.view.tab = self.view.tab.shift(1);
                        self.reset_scroll(Focus::Session);
                        Action::None
                    }
                    KeyCode::Char('[') if self.view.focus == Focus::Session => {
                        self.view.tab = self.view.tab.shift(-1);
                        self.reset_scroll(Focus::Session);
                        Action::None
                    }
                    KeyCode::Down | KeyCode::Char('j') => {
                        self.step(1);
                        Action::None
                    }
                    KeyCode::Up | KeyCode::Char('k') => {
                        self.step(-1);
                        Action::None
                    }
                    KeyCode::Char('r') => self.resume(),
                    KeyCode::Char('g') => self.go_to(),
                    KeyCode::Char('s') => self.suspend(),
                    KeyCode::Char('x') => {
                        self.close_opened(self.pane);
                        Action::None
                    }
                    KeyCode::Enter => match self.view.focus {
                        Focus::Panes => self.go_to(),
                        Focus::Sessions => {
                            self.focus_on(Focus::Session);
                            Action::None
                        }
                        Focus::Session | Focus::Search => self.resume(),
                    },
                    KeyCode::Home
                    | KeyCode::End
                    | KeyCode::PageUp
                    | KeyCode::PageDown
                    | KeyCode::Delete
                    | KeyCode::Insert
                    | KeyCode::F(_)
                    | KeyCode::Char(_)
                    | KeyCode::Null
                    | KeyCode::CapsLock
                    | KeyCode::ScrollLock
                    | KeyCode::NumLock
                    | KeyCode::PrintScreen
                    | KeyCode::Pause
                    | KeyCode::Menu
                    | KeyCode::KeypadBegin
                    | KeyCode::Media(_)
                    | KeyCode::Modifier(_) => Action::None,
                },
            },
        }
    }

    fn on_filter_key(&mut self, key: KeyEvent) -> Action {
        let column = self.view.focus;
        match key.code {
            KeyCode::Esc => {
                self.filter_mut(column).clear();
                self.filtering = false;
            }
            KeyCode::Enter | KeyCode::Down | KeyCode::Up => {
                self.filtering = false;
                if key.code != KeyCode::Enter {
                    self.step(if key.code == KeyCode::Down { 1 } else { -1 });
                }
            }
            KeyCode::Backspace => {
                self.filter_mut(column).pop();
            }
            KeyCode::Char(c) => self.filter_mut(column).push(c),
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Delete
            | KeyCode::Insert
            | KeyCode::F(_)
            | KeyCode::Null
            | KeyCode::CapsLock
            | KeyCode::ScrollLock
            | KeyCode::NumLock
            | KeyCode::PrintScreen
            | KeyCode::Pause
            | KeyCode::Menu
            | KeyCode::KeypadBegin
            | KeyCode::Media(_)
            | KeyCode::Modifier(_) => {}
        }
        self.keep_visible();
        Action::None
    }

    /// Moves the selection onto the first row the filters let through, when
    /// the selected one is filtered out.
    pub(super) fn keep_visible(&mut self) {
        let panes = self.visible_panes();
        if !panes.contains(&self.pane)
            && let Some(first) = panes.first()
        {
            self.pane = *first;
            self.view.session = self.first_session();
        }
        let sessions = self.visible_sessions();
        if !sessions.contains(&self.view.session)
            && let Some(first) = sessions.first()
        {
            self.view.session = *first;
        }
        for list in [Focus::Panes, Focus::Sessions, Focus::Session] {
            self.put_scroll(
                list,
                Scroll {
                    top: 0,
                    follow: true,
                    anchor: None,
                    seek: None,
                },
            );
        }
    }

    fn on_search_key(&mut self, key: KeyEvent) -> Action {
        match key.code {
            KeyCode::Esc => {
                self.close_search();
                Action::None
            }
            KeyCode::Enter => self.choose(),
            KeyCode::Down => {
                self.step(1);
                Action::None
            }
            KeyCode::Up => {
                self.step(-1);
                Action::None
            }
            KeyCode::Backspace => {
                self.view.query.pop();
                Action::Search
            }
            KeyCode::Char(c) => {
                self.view.query.push(c);
                Action::Search
            }
            KeyCode::Left
            | KeyCode::Right
            | KeyCode::Home
            | KeyCode::End
            | KeyCode::PageUp
            | KeyCode::PageDown
            | KeyCode::Tab
            | KeyCode::BackTab
            | KeyCode::Delete
            | KeyCode::Insert
            | KeyCode::F(_)
            | KeyCode::Null
            | KeyCode::CapsLock
            | KeyCode::ScrollLock
            | KeyCode::NumLock
            | KeyCode::PrintScreen
            | KeyCode::Pause
            | KeyCode::Menu
            | KeyCode::KeypadBegin
            | KeyCode::Media(_)
            | KeyCode::Modifier(_) => Action::None,
        }
    }

    pub(crate) fn on_paste(&mut self, text: &str) -> Action {
        let text = text.replace(['\n', '\r', '\t'], " ");
        if self.filtering {
            self.filter_mut(self.view.focus).push_str(&text);
            self.keep_visible();
            Action::None
        } else if self.is_stand_in() {
            Action::None
        } else {
            if self.view.focus != Focus::Search {
                self.back = self.view.focus;
                self.view.focus = Focus::Search;
            }
            self.view.query.push_str(&text);
            Action::Search
        }
    }

    pub(crate) fn set_results(&mut self, results: Vec<Hit>) {
        self.results = results;
        self.result = 0;
        self.reset_scroll(Focus::Search);
    }

    /// Adds the transcript matches a deep search found for the current query.
    pub(crate) fn add_results(&mut self, more: Vec<Hit>, (read, total): (usize, usize)) {
        let known: HashSet<String> = self
            .results
            .iter()
            .map(|hit| hit.agent.session_id.clone())
            .collect();
        self.results.extend(
            more.into_iter()
                .filter(|hit| !known.contains(&hit.agent.session_id)),
        );
        self.deep = read < total;
        self.read = (read, total);
    }

    /// Shuts the search as Esc does: focus goes back, and the query and the
    /// results are cleared.
    fn close_search(&mut self) {
        self.view.focus = self.back;
        self.view.query.clear();
        self.results.clear();
    }

    /// Chooses the result: the search closes and the result's session is
    /// shown in the session column, in the pane that lists it, else in an
    /// opened pane. Nothing resumes and Rex keeps its pane.
    pub(super) fn choose(&mut self) -> Action {
        let Some(agent) = self.results.get(self.result).map(|hit| hit.agent.clone()) else {
            return Action::None;
        };
        self.close_search();
        let id = agent.session_id.clone();
        if self.place_of(&id).is_none() {
            if !self.opened.iter().any(|opened| opened.session_id == id) {
                self.opened.push(agent);
            }
            self.want = Some(opened_block(&id));
            self.merge();
        }
        if let Some((pane, session)) = self.place_of(&id) {
            // A pane asked for before would pull the selection away at the next
            // list.
            self.want = None;
            self.pane = pane;
            self.view.session = session;
            // A filter that hides the chosen session would hide what was asked
            // for.
            if !self.visible_panes().contains(&pane) {
                self.filter_mut(Focus::Panes).clear();
            }
            if !self.visible_sessions().contains(&session) {
                self.filter_mut(Focus::Sessions).clear();
                self.view.show_scratch |= !self.visible_sessions().contains(&session);
            }
            self.scroll_mut(Focus::Panes).follow = true;
            self.reset_scroll(Focus::Sessions);
            self.reset_scroll(Focus::Session);
            self.focus_here(Focus::Session);
        }
        Action::None
    }

    /// Moves the focused list's selection by `by` rows the filters let
    /// through; in the session column, scrolls it.
    fn step(&mut self, by: isize) {
        // A pane that lists no sessions leaves the keys to the session.
        let focus = match self.view.focus {
            Focus::Sessions if !self.lists_sessions() => Focus::Session,
            Focus::Panes | Focus::Sessions | Focus::Session | Focus::Search => self.view.focus,
        };
        match focus {
            Focus::Panes => {
                let rows = self.visible_panes();
                if let Some(next) = moved_in(&rows, self.pane, by) {
                    self.pane = next;
                    self.view.session = self.first_session();
                    self.reset_scroll(Focus::Sessions);
                    self.reset_scroll(Focus::Session);
                }
            }
            Focus::Sessions => {
                let rows = self.visible_sessions();
                if let Some(next) = moved_in(&rows, self.view.session, by) {
                    self.view.session = next;
                    self.reset_scroll(Focus::Session);
                }
            }
            Focus::Session => {
                self.scroll(Focus::Session, i16::try_from(by).unwrap_or(0));
                return;
            }
            Focus::Search => {
                let len = self.results.len();
                if len > 0 {
                    self.result = self.result.saturating_add_signed(by).min(len - 1);
                }
            }
        }
        self.scroll_mut(focus).follow = true;
        self.fades.get_mut(focus).touch(self.now);
    }
}
