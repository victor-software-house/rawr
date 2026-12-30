//! Opt-in periodic daemon auto-suspend for unfocused idle Claude Code panes.

use std::{
    collections::HashSet,
    hash::BuildHasher,
    io::{self, Write as _},
    thread,
    time::{Duration, SystemTime},
};

use rawr_core::{index::BlockId, protocol::Pane, session, status::Status};

use super::state::{Hub, hold};
use crate::suspend::{self, BusyPolicy, DraftPolicy, Mode, Options, Target};

/// How often the daemon checks for eligible idle panes when `suspend.after` is
/// configured.
const AUTO_SUSPEND_EVERY: Duration = Duration::from_secs(60);

/// Selects live unfocused panes in `open` that read `Idle` or `Done` and have
/// had no user or assistant transcript message for at least `threshold`.
pub(crate) fn eligible_panes<'a, S: BuildHasher>(
    open: &'a [Pane],
    focused: &HashSet<String, S>,
    threshold: Duration,
    now: SystemTime,
) -> Vec<(&'a Pane, Duration)> {
    open.iter()
        .filter(|pane| !pane.closed && !pane.opened)
        .filter(|pane| !focused.contains(&pane.block_id))
        .filter(|pane| matches!(pane.status, Status::Idle | Status::Done))
        .filter_map(|pane| {
            let (agent, live) = pane.sessions.first()?;
            if !*live {
                return None;
            }
            let age = session::conversation_idle(&agent.transcript, now)?;
            (age >= threshold).then_some((pane, age))
        })
        .collect()
}

/// Runs the background auto-suspend loop for panes idle past `threshold`.
pub(super) fn run_auto_suspend(hub: &Hub, threshold: Duration, grace: Duration) -> ! {
    let options = Options {
        busy: BusyPolicy::Refuse,
        draft: DraftPolicy::Skip,
        mode: Mode::Apply,
        grace,
    };
    loop {
        thread::sleep(AUTO_SUSPEND_EVERY);
        let candidates: Vec<(String, Duration)> = {
            let state = hold(&hub.state);
            eligible_panes(&state.open, &state.focused, threshold, SystemTime::now())
                .into_iter()
                .map(|(pane, age)| (pane.block_id.clone(), age))
                .collect()
        };
        for (block_raw, age) in candidates {
            let Ok(block) = BlockId::try_new(&block_raw) else {
                continue;
            };
            if let Ok(row) = suspend::one(&Target::Block(block), options) {
                let _ = writeln!(
                    io::stderr(),
                    "auto-suspended {} (session {}, idle {}s)",
                    row.block,
                    row.session,
                    age.as_secs()
                );
            }
        }
    }
}
