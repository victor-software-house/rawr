//! `rawr go <session>`: shows the pane that recorded a session in the Rex
//! app, as `g` does in the app.
//!
//! The app's go-to and this command share `show_pane`, which brings the pane
//! into view and checks that Rex now draws it. The command works with no rawr
//! window open: it asks the Rex server, never the daemon.

use std::path::Path;

use anyhow::{Context, Result};
use serde::Serialize;

use crate::resume::{self, SessionId};
use crate::rex::Client;

/// What `rawr go` reports: the session, and the Rex session and pane it
/// showed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct Went {
    pub(crate) session: String,
    pub(crate) rex_session: String,
    pub(crate) block: String,
}

impl Went {
    /// The one line `rawr go` prints.
    pub(crate) fn line(&self) -> String {
        format!(
            "Showed session {} in pane {}, of Rex session {}",
            self.session, self.block, self.rex_session
        )
    }
}

/// Shows the pane that recorded `session`, found in the pane indexes under
/// `state`, else among the transcripts under `claude`.
///
/// # Errors
///
/// Fails when the session is not found, no pane recorded it, no Rex session
/// has that pane, or the Rex server refuses a call or does not bring the pane
/// into view.
pub(crate) fn run(
    client: &mut Client,
    state: &Path,
    claude: &Path,
    session: &SessionId,
) -> Result<Went> {
    let recorded = resume::locate(state, claude, session)?;
    let block = recorded.block.with_context(|| {
        format!("no pane recorded session {session}, so there is no pane to show")
    })?;
    let home = resume::session_of(client, &block)?
        .with_context(|| format!("{} is in no Rex session", block.rex_id()))?;
    let window_id = window_of(client, &home.id, &block.rex_id())?;
    show_pane(client, &home.id, (&home.id, &block.rex_id()), &window_id)?;
    Ok(Went {
        session: session.to_string(),
        rex_session: home.id,
        block: block.rex_id(),
    })
}

/// The window of `session_id` that shows `block_id`.
///
/// # Errors
///
/// Fails when the Rex server refuses the call, or the session has no such
/// pane.
pub(crate) fn window_of(client: &mut Client, session_id: &str, block_id: &str) -> Result<String> {
    client
        .view(session_id)?
        .find(block_id)
        .map(|(_, window, _)| window.id.clone())
        .context("the pane is no longer in its session")
}

/// Brings `pane`, a block of a Rex session by their IDs, into view in its
/// window `window_id`, asks the Rex app attached to `near` to show it, and
/// checks that Rex now draws it.
///
/// # Errors
///
/// Fails when the Rex server refuses a call, no Rex app is connected to show
/// the pane, or the pane did not come into view.
pub(crate) fn show_pane(
    client: &mut Client,
    near: &str,
    pane: (&str, &str),
    window_id: &str,
) -> Result<()> {
    let (session_id, block_id) = pane;
    reveal(client, session_id, block_id)?;
    client.show(near, session_id, window_id)?;
    shown(client, session_id, block_id, window_id)
}

/// Brings `block_id` into view in its session: its window active, no other
/// block zoomed over it, and its floating layer drawn.
///
/// # Errors
///
/// Fails when the Rex server refuses a call, or the session has no such pane.
pub(crate) fn reveal(client: &mut Client, session_id: &str, block_id: &str) -> Result<()> {
    let view = client.view(session_id)?;
    let (_, window, layer) = view
        .find(block_id)
        .context("the pane is no longer in its session")?;
    if window
        .zoomed_block_id
        .as_deref()
        .is_some_and(|zoomed| zoomed != block_id)
    {
        client.unzoom(session_id, block_id)?;
    }
    if layer.minimized() {
        client.restore_layer(session_id, &layer.id)?;
    }
    client.focus_block(session_id, block_id)
}

/// Checks that Rex now draws `block_id`: its window is the active one, no
/// other block is zoomed over it, and its layer is not minimized.
///
/// # Errors
///
/// Fails when the Rex server refuses the call, or the pane is not in view.
pub(crate) fn shown(
    client: &mut Client,
    session_id: &str,
    block_id: &str,
    window_id: &str,
) -> Result<()> {
    let view = client.view(session_id)?;
    let (_, window, layer) = view
        .find(block_id)
        .context("the pane is no longer in its session")?;
    let active = view.active_window_id.as_deref() == Some(window_id);
    let covered = window
        .zoomed_block_id
        .as_deref()
        .is_some_and(|zoomed| zoomed != block_id);
    anyhow::ensure!(
        active && !covered && !layer.minimized(),
        "the pane did not come into view, so rawr stayed where it is"
    );
    Ok(())
}

#[cfg(test)]
mod tests;
