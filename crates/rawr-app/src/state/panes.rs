//! Pane list merging, filtering, selection, and session resolution.

use rawr_core::protocol::{Focus, Pane};
use rawr_core::session::{Agent, is_scratch};
use rawr_core::status::Status;

use super::App;
use super::model::{
    Action, Link, Listed, lists, newest, opened_block, opened_pane, passes, rank, session_in,
};

impl App {
    /// Takes a new list of panes from the daemon, and lists them as
    /// [`App::merge`] does.
    pub(crate) fn set_panes(&mut self, mut panes: Vec<Pane>) {
        // A stand-in lists its own pane alone.
        if let Some(block) = &self.stand_in {
            panes.retain(|pane| &pane.block_id == block);
        }
        let first = self.link == Link::Connecting;
        self.listed = panes;
        self.link = Link::Live;
        self.merge();
        // A stand-in opens on the pane's sessions when it lists them, else on
        // the session.
        if first && self.is_stand_in() {
            let focus = if self.lists_sessions() {
                Focus::Sessions
            } else {
                Focus::Session
            };
            (self.focus, self.lead, self.back) = (focus, focus, focus);
        }
    }

    /// Lists the daemon's panes and an opened pane for each opened session
    /// none of them lists, sorted by attention with the opened panes first,
    /// and keeps the selection on the same pane when it is still there. An
    /// opened session that a daemon pane lists now leaves the opened ones, and
    /// the selection follows it to that pane.
    pub(super) fn merge(&mut self) {
        // The pane asked for, until the feed lists it; then the one selected.
        let mut kept = self
            .want
            .clone()
            .or_else(|| self.selected().map(|pane| pane.block_id.clone()));
        let mut followed = None;
        let listed = &self.listed;
        self.opened.retain(|agent| {
            let Some(pane) = listed.iter().find(|pane| lists(pane, &agent.session_id)) else {
                return true;
            };
            if kept.as_deref() == Some(opened_block(&agent.session_id).as_str()) {
                kept = Some(pane.block_id.clone());
                followed = Some(agent.session_id.clone());
            }
            false
        });
        let mut panes = self.listed.clone();
        panes.extend(self.opened.iter().map(opened_pane));
        panes.sort_by(|a, b| {
            b.opened
                .cmp(&a.opened)
                .then_with(|| a.closed.cmp(&b.closed))
                .then_with(|| rank(a.status).cmp(&rank(b.status)))
                .then_with(|| newest(a).cmp(&newest(b)))
        });
        let before = self.pane;
        self.panes = panes;
        let found = kept
            .as_ref()
            .and_then(|id| self.panes.iter().position(|pane| &pane.block_id == id));
        if found.is_some() {
            self.want = None;
        }
        self.pane = found.unwrap_or(0).min(self.panes.len().saturating_sub(1));
        // A selection the list no longer shows moves to the first it does.
        let visible = self.visible_panes();
        if !visible.contains(&self.pane)
            && let Some(first) = visible.first()
        {
            self.pane = *first;
        }
        // A pane that moved in the list stays in view.
        if self.pane != before {
            self.scroll_mut(Focus::Panes).follow = true;
        }
        if let Some(place) =
            followed.and_then(|id| self.selected().and_then(|pane| session_in(pane, &id)))
        {
            self.session = place;
        }
        self.session = self.session.min(self.session_count().saturating_sub(1));
    }

    fn session_count(&self) -> usize {
        self.selected().map_or(0, |pane| pane.sessions.len())
    }

    /// The panes the panes filter lets through, by index.
    pub(crate) fn visible_panes(&self) -> Vec<usize> {
        let filter = self.filter(Focus::Panes);
        self.panes
            .iter()
            .enumerate()
            // A stopped pane whose session was resumed elsewhere is listed
            // once, where it runs now.
            .filter(|(_, pane)| self.moved_to(pane).is_none())
            .filter(|(_, pane)| {
                passes(
                    filter,
                    &format!(
                        "{} {} {} {}",
                        pane.title(),
                        pane.name,
                        pane.tab,
                        pane.msg.as_deref().unwrap_or_default()
                    ),
                )
            })
            .map(|(index, _)| index)
            .collect()
    }

    /// The pane that runs a stopped pane's last session now, when it was
    /// resumed in another one: the stopped pane is what it left behind.
    pub(crate) fn moved_to(&self, pane: &Pane) -> Option<&Pane> {
        if pane.status != Status::Stopped {
            return None;
        }
        let (agent, _) = pane.sessions.first()?;
        self.running(&agent.session_id)
            .and_then(|index| self.panes.get(index))
            .filter(|other| other.block_id != pane.block_id)
    }

    /// The selected pane's sessions the sessions filter lets through, titled
    /// ones first, then the scratch ones when they are shown.
    pub(crate) fn visible_sessions(&self) -> Vec<usize> {
        let filter = self.filter(Focus::Sessions);
        let Some(pane) = self.selected() else {
            return Vec::new();
        };
        let (scratch, titled): (Listed, Listed) = pane
            .sessions
            .iter()
            .enumerate()
            .filter(|(_, (agent, _))| passes(filter, &format!("{} {}", agent.title, agent.cwd)))
            .map(|(index, (agent, _))| (index, is_scratch(agent)))
            .partition(|(_, scratch)| *scratch);
        let shown = if self.show_scratch {
            scratch
        } else {
            Vec::new()
        };
        titled
            .into_iter()
            .chain(shown)
            .map(|(index, _)| index)
            .collect()
    }

    /// Whether the pane view lists the pane's sessions: when it has more
    /// than one, or a filter is set on them.
    pub(crate) fn lists_sessions(&self) -> bool {
        !self.filter(Focus::Sessions).is_empty()
            || self.selected().is_some_and(|pane| pane.sessions.len() > 1)
    }

    /// The first session the selected pane lists.
    pub(super) fn first_session(&self) -> usize {
        self.visible_sessions().first().copied().unwrap_or(0)
    }

    /// The session `r` resumes: the one shown, or the selected pane's newest
    /// that no running Claude has open.
    fn chosen(&self) -> Option<Agent> {
        match self.focus {
            Focus::Search => self
                .results
                .get(self.result)
                .filter(|hit| self.running(&hit.agent.session_id).is_none())
                .map(|hit| hit.agent.clone()),
            Focus::Sessions | Focus::Session => self
                .selected()
                .and_then(|pane| pane.sessions.get(self.session))
                .filter(|(_, live)| !live)
                .map(|(agent, _)| agent.clone()),
            Focus::Panes => self.selected().and_then(|pane| {
                pane.sessions
                    .iter()
                    .find(|(_, live)| !live)
                    .map(|(agent, _)| agent.clone())
            }),
        }
    }

    /// The pane whose Claude runs `session_id` now, when the sidebar has it.
    pub(crate) fn running(&self, session_id: &str) -> Option<usize> {
        self.panes.iter().position(|pane| {
            pane.status != Status::Stopped
                && pane
                    .sessions
                    .first()
                    .is_some_and(|(agent, live)| *live && agent.session_id == session_id)
        })
    }

    pub(super) fn resume(&self) -> Action {
        self.chosen().map_or(Action::None, Action::Resume)
    }

    /// The pane that lists the session `session_id`, and its place there:
    /// one the list shows before one it hides.
    pub(super) fn place_of(&self, session_id: &str) -> Option<(usize, usize)> {
        self.panes
            .iter()
            .enumerate()
            .filter_map(|(index, pane)| {
                session_in(pane, session_id).map(|place| (index, pane, place))
            })
            .min_by_key(|(_, pane, _)| self.moved_to(pane).is_some())
            .map(|(index, _, place)| (index, place))
    }

    /// Closes the opened pane at `index`, if it is one. When it was the
    /// selected pane, the first pane is selected.
    pub(super) fn close_opened(&mut self, index: usize) {
        let Some(id) = self
            .panes
            .get(index)
            .filter(|pane| pane.opened)
            .and_then(|pane| pane.sessions.first())
            .map(|(agent, _)| agent.session_id.clone())
        else {
            return;
        };
        let before = self.selected().map(|pane| pane.block_id.clone());
        self.opened.retain(|agent| agent.session_id != id);
        self.merge();
        if self.selected().map(|pane| pane.block_id.clone()) != before {
            self.session = self.first_session();
            self.reset_scroll(Focus::Sessions);
            self.reset_scroll(Focus::Session);
        }
    }

    /// Shows the selected pane; a closed one has no pane to show, so its
    /// session resumes instead. A stand-in shows no other pane and goes
    /// nowhere.
    pub(super) fn go_to(&self) -> Action {
        if self.is_stand_in() {
            return Action::None;
        }
        match self.selected() {
            Some(pane) if pane.closed => self.resume(),
            Some(pane) => Action::GoTo {
                session_id: pane.session_id.clone(),
                block_id: pane.block_id.clone(),
            },
            None => Action::None,
        }
    }

    /// Suspends the selected live pane into a stand-in, confirming force on a
    /// second `s` press after a prompt-draft refusal.
    pub(super) fn suspend(&mut self) -> Action {
        if self.is_stand_in() {
            return Action::None;
        }
        let Some(pane) = self.selected() else {
            return Action::None;
        };
        if pane.closed || pane.opened || pane.status == Status::Stopped {
            return Action::None;
        }
        let block_id = pane.block_id.clone();
        let force = self.pending_force_suspend.as_deref() == Some(block_id.as_str());
        self.pending_force_suspend = None;
        Action::Suspend { block_id, force }
    }

    /// The session the session column shows: the search hit, or the
    /// selected session of the selected pane.
    pub(crate) fn current(&self) -> Option<&Agent> {
        match self.focus {
            Focus::Search => self.results.get(self.result).map(|hit| &hit.agent),
            Focus::Panes | Focus::Sessions | Focus::Session => self
                .selected()
                .and_then(|pane| pane.sessions.get(self.session))
                .map(|(agent, _)| agent),
        }
    }
}
