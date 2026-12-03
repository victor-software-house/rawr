//! Batch idle suspension for `rawr suspend --idle <duration>`.

use std::path::Path;
use std::time::{Duration, SystemTime};

use anyhow::Result;
use rawr_core::index::{BlockId, PaneIndex};
use rawr_core::session;
use rawr_core::status::Status;
use rawr_rex::{Block, Client, Session, session_is_gone, status};

use super::teardown::{
    is_claude_foreground, launch_stand_in, stop_process_group, underlying_shell,
};
use super::{Fate, Mode, Options, Row, check_draft};
use crate::resume::pane::own_shell;

pub(crate) fn run(
    client: &mut Client,
    state: &Path,
    threshold: Duration,
    options: Options,
    exe: &Path,
    now: SystemTime,
) -> Result<Vec<Row>> {
    let mut rows = Vec::new();
    for rex_session in client.sessions()? {
        let blocks = match client.blocks(&rex_session) {
            Ok(blocks) => blocks,
            Err(error) if session_is_gone(&error) => continue,
            Err(error) => return Err(error),
        };
        for block in blocks {
            if let Some(row) = evaluate_block(
                client,
                &rex_session,
                &block,
                state,
                threshold,
                options,
                exe,
                now,
            ) {
                rows.push(row);
            }
        }
    }
    Ok(rows)
}

#[expect(
    clippy::too_many_arguments,
    reason = "private helper isolating per-pane idle suspension failures"
)]
fn evaluate_block(
    client: &mut Client,
    rex_session: &Session,
    block: &Block,
    state: &Path,
    threshold: Duration,
    options: Options,
    exe: &Path,
    now: SystemTime,
) -> Option<Row> {
    if !block.is_terminal() {
        return None;
    }
    let block_id = BlockId::try_new(&block.id).ok()?;
    let pane = PaneIndex::load(state, &block_id).ok()?;
    let newest = pane.entries().first()?;
    let records = client.program_status(rex_session, block).ok().flatten()?;
    let pane_status = status::from_records(&records);
    if !matches!(pane_status, Status::Idle | Status::Done) || status::has_working_record(&records) {
        return None;
    }
    let idle_age = session::conversation_idle(&newest.transcript, now)?;
    if idle_age < threshold {
        return None;
    }
    let idle_secs = idle_age.as_secs();
    let title = session::transcript_title(&newest.transcript).map_or_else(
        || session::UNTITLED.to_owned(),
        |title| session::sanitize(&title),
    );
    let session_id = newest.session_id.clone();
    let processes = match client.processes(&rex_session.id, &block.id) {
        Ok(processes) => processes,
        Err(error) => {
            return Some(Row::skipped(
                block.id.clone(),
                session_id,
                title,
                idle_secs,
                format!("{error:#}"),
            ));
        }
    };
    if !is_claude_foreground(&processes) {
        return Some(Row::skipped(
            block.id.clone(),
            session_id,
            title,
            idle_secs,
            "foreground process is not Claude Code".to_owned(),
        ));
    }
    let Some(shell_pid) = underlying_shell(&processes) else {
        return Some(Row::skipped(
            block.id.clone(),
            session_id,
            title,
            idle_secs,
            "no underlying pane shell".to_owned(),
        ));
    };
    if let Err(error) = check_draft(client, &rex_session.id, &block.id, options.draft) {
        return Some(Row::skipped(
            block.id.clone(),
            session_id,
            title,
            idle_secs,
            format!("{error:#}"),
        ));
    }
    if options.mode == Mode::DryRun {
        return Some(Row {
            block: block.id.clone(),
            session: session_id,
            title,
            idle_secs: Some(idle_secs),
            outcome: Fate::WouldSuspend,
            reason: None,
        });
    }
    let foreground_pid = processes.foreground.as_ref()?.pid;
    let result = stop_process_group(foreground_pid, shell_pid, options.grace, || {
        let current = client.processes(&rex_session.id, &block.id)?;
        Ok(own_shell(&current).is_some())
    })
    .and_then(|()| launch_stand_in(client, &rex_session.id, &block.id, exe));
    match result {
        Ok(()) => Some(Row {
            block: block.id.clone(),
            session: session_id,
            title,
            idle_secs: Some(idle_secs),
            outcome: Fate::Suspended,
            reason: None,
        }),
        Err(error) => Some(Row::skipped(
            block.id.clone(),
            session_id,
            title,
            idle_secs,
            format!("{error:#}"),
        )),
    }
}
