//! Batch idle suspension for `rawr suspend --idle <duration>`.

use std::{
    path::Path,
    time::{Duration, SystemTime},
};

use anyhow::{Context, Result, ensure};
use rawr_core::{
    index::{BlockId, PaneIndex},
    session,
    status::Status,
};
use rawr_rex::{Block, Client, Session, session_is_gone, status};

use super::{
    Fate, Mode, Options, Row, check_draft,
    teardown::{is_claude_foreground, launch_stand_in, stop_process_group, underlying_shell},
};
use crate::resume::pane::own_shell;

struct IdleContext<'a> {
    state: &'a Path,
    threshold: Duration,
    options: Options,
    exe: &'a Path,
    now: SystemTime,
}

pub(crate) fn run(
    client: &mut Client,
    state: &Path,
    threshold: Duration,
    options: Options,
    exe: &Path,
    now: SystemTime,
) -> Result<Vec<Row>> {
    let ctx = IdleContext {
        state,
        threshold,
        options,
        exe,
        now,
    };
    let mut rows = Vec::new();
    for rex_session in client.sessions()? {
        let blocks = match client.blocks(&rex_session) {
            Ok(blocks) => blocks,
            Err(error) if session_is_gone(&error) => continue,
            Err(error) => return Err(error),
        };
        for block in blocks {
            if let Some(row) = evaluate_block(client, &rex_session, &block, &ctx) {
                rows.push(row);
            }
        }
    }
    Ok(rows)
}

fn evaluate_block(
    client: &mut Client,
    rex_session: &Session,
    block: &Block,
    ctx: &IdleContext<'_>,
) -> Option<Row> {
    block.is_terminal().then_some(())?;
    let block_id = BlockId::try_new(&block.id).ok()?;
    let pane = PaneIndex::load(ctx.state, &block_id).ok()?;
    let newest = pane.entries().first()?;
    let records = client.program_status(rex_session, block).ok().flatten()?;
    (matches!(status::from_records(&records), Status::Idle | Status::Done)
        && !status::has_working_record(&records))
    .then_some(())?;
    let idle_secs = session::conversation_idle(&newest.transcript, ctx.now)
        .filter(|age| *age >= ctx.threshold)?
        .as_secs();
    let title = session::transcript_title(&newest.transcript).map_or_else(
        || session::UNTITLED.to_owned(),
        |title| session::sanitize(&title),
    );
    let session_id = newest.session_id.clone();
    Some(
        match suspend_candidate(client, &rex_session.id, &block.id, ctx.options, ctx.exe) {
            Ok(outcome) => Row {
                block: block.id.clone(),
                session: session_id,
                title,
                idle_secs: Some(idle_secs),
                outcome,
                reason: None,
            },
            Err(error) => Row::skipped(
                block.id.clone(),
                session_id,
                title,
                idle_secs,
                format!("{error:#}"),
            ),
        },
    )
}

fn suspend_candidate(
    client: &mut Client,
    rex_session: &str,
    block_id: &str,
    options: Options,
    exe: &Path,
) -> Result<Fate> {
    let processes = client.processes(rex_session, block_id)?;
    ensure!(
        is_claude_foreground(&processes),
        "foreground process is not Claude Code"
    );
    let shell_pid = underlying_shell(&processes).context("no underlying pane shell")?;
    check_draft(client, rex_session, block_id, options.draft)?;
    match options.mode {
        Mode::DryRun => Ok(Fate::WouldSuspend),
        Mode::Apply => {
            let foreground_pid = processes
                .foreground
                .as_ref()
                .context("pane has no foreground process")?
                .pid;
            stop_process_group(foreground_pid, shell_pid, options.grace, || {
                let current = client.processes(rex_session, block_id)?;
                Ok(own_shell(&current).is_some())
            })?;
            launch_stand_in(client, rex_session, block_id, exe)?;
            Ok(Fate::Suspended)
        }
    }
}

#[cfg(test)]
mod tests;
