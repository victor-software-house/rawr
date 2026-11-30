//! What the daemon does in Rex for a window: going to a pane, handing a
//! floating window over to a copy in another tab. The window only asks;
//! nothing here runs in it.

use std::env;

use anyhow::{Context, Result};

use super::Here;
use crate::app::state::Carry;
use crate::go;
use crate::rex::{Client, Endpoint};

/// What going to a pane needs from the daemon afterwards.
pub(super) enum Went {
    /// The pane shows; nothing more to do.
    Shown,
    /// A copy starts over the pane; once it has drawn, it takes over (see
    /// [`take_over`]).
    Handed,
}

fn connect() -> Result<Client> {
    Client::connect(&Endpoint::from_environment()?)
}

/// Shows `block_id` in the Rex app. When the window `here` floats in another
/// tab, it starts a copy of the app over the pane instead, out of sight and
/// at the window's own size, as view `view`.
pub(super) fn go_to(
    here: Option<&Here>,
    session_id: &str,
    block_id: &str,
    view: u64,
) -> Result<Went> {
    let mut client = connect()?;
    let window_id = go::window_of(&mut client, session_id, block_id)?;
    let floating = match here {
        Some(here) => client
            .view(&here.session)?
            .find(&here.block)
            .filter(|(_, own, layer)| layer.floats() && own.id != window_id)
            .map(|(_, _, layer)| layer.bounds),
        None => None,
    };
    let (Some(bounds), Some(here)) = (floating, here) else {
        go::show_pane(
            &mut client,
            here.map_or(session_id, |here| here.session.as_str()),
            (session_id, block_id),
            &window_id,
        )?;
        return Ok(Went::Shown);
    };
    let size = client.terminal_size(&here.session, &here.block)?;
    let exe = env::current_exe().context("find the rawr binary")?;
    client.float_command(
        session_id,
        &window_id,
        bounds,
        &[
            exe.display().to_string(),
            "--view".to_owned(),
            view.to_string(),
        ],
        &size,
    )?;
    Ok(Went::Handed)
}

/// Once the copy `new` has drawn: brings `target` into view, focuses the
/// copy over it, asks the Rex app to show its tab, and closes `old`, by its
/// block ID.
pub(super) fn take_over(new: &Here, target: &str, old: &Here) -> Result<()> {
    let mut client = connect()?;
    go::reveal(&mut client, &new.session, target)?;
    client.focus_block(&new.session, &new.block)?;
    let window_id = client
        .view(&new.session)?
        .find(&new.block)
        .map(|(_, window, _)| window.id.clone())
        .context("the new window is no longer in its session")?;
    client.show(&old.session, &new.session, &window_id)?;
    go::shown(&mut client, &new.session, &new.block, &window_id)?;
    client.close_block(&old.session, &old.block)
}

/// Whether the window `here` floats over its tab.
pub(super) fn floats(here: &Here) -> Result<bool> {
    Ok(connect()?
        .view(&here.session)?
        .find(&here.block)
        .is_some_and(|(_, _, layer)| layer.floats()))
}

/// The carry a hand-off gives the copy: the old window's view, with the
/// pane it went to selected.
pub(super) fn handed(mut carry: Carry, target: &str) -> Carry {
    carry.select = Some(target.to_owned());
    carry
}
