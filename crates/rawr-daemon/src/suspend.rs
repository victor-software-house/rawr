//! `rawr suspend`: replace idle Claude Code panes with `rawr --startup`
//! stand-ins in place, on demand or from `rawr daemon`.

pub mod teardown;

use std::path::Path;
use std::str::FromStr;
use std::time::{Duration, SystemTime};
use std::{env, error, fmt, thread};

use anyhow::{Context, Result, bail};
use rawr_core::index::{self, BlockId, PaneIndex};
use rawr_core::session::{self, SessionId};
use rawr_core::status::Status;
use rawr_rex::{Client, Endpoint, has_prompt_draft, session_is_gone, status};
use serde::Serialize;
use teardown::{launch_stand_in, stop_process_group, underlying_shell};

use crate::resume::pane::own_shell;

/// Poll cadence while `--wait` waits for a busy pane to settle.
const WAIT_POLL: Duration = Duration::from_millis(500);

/// Target accepted by `rawr suspend <target>`: a Claude session UUID or a Rex
/// block ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Target {
    /// Claude session UUID.
    Session(SessionId),
    /// Rex block ID.
    Block(BlockId),
}

impl FromStr for Target {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> Result<Self> {
        if let Ok(session) = text.parse::<SessionId>() {
            return Ok(Self::Session(session));
        }
        if let Ok(block) = BlockId::try_new(text) {
            return Ok(Self::Block(block));
        }
        bail!(
            "`{text}` is neither a Claude session UUID nor a Rex block ID (such as block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08)"
        )
    }
}

/// Whether `rawr suspend` stops processes or only previews eligible candidates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Preview matching panes without signalling any process.
    DryRun,
    /// Terminate the foreground process group and start `rawr --startup`.
    Apply,
}

/// How `rawr suspend` handles unsent prompt drafts or unreadable screen
/// captures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DraftPolicy {
    /// Fail closed / skip panes with unsent drafts or unreadable captures.
    Skip,
    /// Proceed despite prompt-box text or an unreadable capture (`--force`).
    Force,
}

/// How `rawr suspend <target>` handles a `Working` or `Blocked` pane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusyPolicy {
    /// Refuse immediately naming the pane's status.
    Refuse,
    /// Wait until the pane reads `Idle` or `Done` with no working record.
    Wait,
}

/// What happened to one candidate pane during `rawr suspend`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fate {
    /// Process group stopped and `rawr --startup` launched in place.
    Suspended,
    /// Dry-run match; no process was signalled.
    WouldSuspend,
    /// Pane was skipped (for example due to an unsent prompt draft).
    Skipped,
}

impl Fate {
    /// Human-readable label shown in tables.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Suspended => "suspended",
            Self::WouldSuspend => "would suspend",
            Self::Skipped => "skipped",
        }
    }
}

/// Summary of one pane evaluated or suspended by `rawr suspend`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// Rex block ID.
    pub block: String,
    /// Newest Claude session UUID recorded in the pane.
    pub session: String,
    /// Display title of the session.
    pub title: String,
    /// Seconds since the newest `user` or `assistant` transcript message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub idle_secs: Option<u64>,
    /// Outcome for this pane.
    pub outcome: Fate,
    /// Reason when skipped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

impl Row {
    /// One human-readable summary line for single-target `rawr suspend`.
    #[must_use]
    pub fn line(&self) -> String {
        match self.outcome {
            Fate::Suspended => format!("Suspended {} in pane {}", self.session, self.block),
            Fate::WouldSuspend => format!("Would suspend {} in pane {}", self.session, self.block),
            Fate::Skipped => format!(
                "Skipped {} in pane {}: {}",
                self.session,
                self.block,
                self.reason.as_deref().unwrap_or("ineligible")
            ),
        }
    }
}

/// Error returned when a pane is refused because it holds an unsent prompt
/// draft or its Rex screen capture could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftRefused {
    /// Target Rex block ID.
    pub block: String,
    /// Human-readable refusal reason.
    pub reason: String,
}

impl fmt::Display for DraftRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl error::Error for DraftRefused {}

/// Options controlling one `rawr suspend` operation.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Behaviour when the pane is `Working` or `Blocked`.
    pub busy: BusyPolicy,
    /// Behaviour when the prompt box has an unsent draft or cannot be read.
    pub draft: DraftPolicy,
    /// Whether to apply or dry-run.
    pub mode: Mode,
    /// Grace period between `SIGTERM` and `SIGKILL`.
    pub grace: Duration,
}

/// Suspends one live Claude Code pane identified by `target` and replaces it
/// with `<running-binary> --startup`.
///
/// # Errors
///
/// Fails when `target` is not found in Rex, is busy/blocked (without
/// `BusyPolicy::Wait`), has no underlying shell, holds an unsent prompt draft
/// (without `DraftPolicy::Force`), or teardown / stand-in launch fails.
pub fn one(target: &Target, options: Options) -> Result<Row> {
    let state = index::state_dir()?;
    let claude = session::claude_dir()?;
    let block = resolve_block(target, &state, &claude)?;
    let mut client = Client::connect(&Endpoint::from_environment()?)?;
    let exe = env::current_exe().context("find the rawr binary")?;
    one_with(&mut client, &state, &block, options, &exe)
}

/// Suspends every live Claude Code pane whose status is `Idle` or `Done`, has
/// no working child record, and whose newest `user` or `assistant` transcript
/// message is at least `threshold` old.
///
/// # Errors
///
/// Fails when connecting to Rex, listing blocks, or reading pane indexes fails.
pub fn idle(threshold: Duration, options: Options) -> Result<Vec<Row>> {
    let state = index::state_dir()?;
    let mut client = Client::connect(&Endpoint::from_environment()?)?;
    let exe = env::current_exe().context("find the rawr binary")?;
    idle_with(
        &mut client,
        &state,
        threshold,
        options,
        &exe,
        SystemTime::now(),
    )
}

fn resolve_block(target: &Target, state: &Path, claude: &Path) -> Result<BlockId> {
    match target {
        Target::Block(block) => Ok(block.clone()),
        Target::Session(session_id) => {
            let recorded = session::locate(state, claude, session_id)?;
            recorded
                .block
                .with_context(|| format!("session {session_id} was not recorded by any Rex pane"))
        }
    }
}

pub(crate) fn one_with(
    client: &mut Client,
    state: &Path,
    block: &BlockId,
    options: Options,
    exe: &Path,
) -> Result<Row> {
    let rex_session = client
        .session_of(block)?
        .with_context(|| format!("{} is in no live Rex session", block.rex_id()))?;
    let pane = PaneIndex::load(state, block)?;
    let newest = pane
        .entries()
        .first()
        .with_context(|| format!("{} has no recorded Claude session", block.rex_id()))?;
    let title = session::transcript_title(&newest.transcript).map_or_else(
        || session::UNTITLED.to_owned(),
        |title| session::sanitize(&title),
    );
    let idle_secs = session::conversation_idle(&newest.transcript, SystemTime::now())
        .map(|duration| duration.as_secs());

    wait_or_check_idle(client, &rex_session.id, &block.rex_id(), options.busy)?;

    let processes = client.processes(&rex_session.id, &block.rex_id())?;
    let shell_pid = underlying_shell(&processes).with_context(|| {
        format!(
            "pane {} has no underlying shell and would close if Claude exited; rawr stopped nothing",
            block.rex_id()
        )
    })?;
    let foreground_pid = processes
        .foreground
        .as_ref()
        .map(|proc| proc.pid)
        .with_context(|| format!("pane {} has no foreground process", block.rex_id()))?;

    check_draft(client, &rex_session.id, &block.rex_id(), options.draft)?;

    if options.mode == Mode::DryRun {
        return Ok(Row {
            block: block.rex_id(),
            session: newest.session_id.clone(),
            title,
            idle_secs,
            outcome: Fate::WouldSuspend,
            reason: None,
        });
    }

    let session_id_str = rex_session.id;
    let block_id_str = block.rex_id();
    stop_process_group(foreground_pid, shell_pid, options.grace, || {
        let current = client.processes(&session_id_str, &block_id_str)?;
        Ok(own_shell(&current).is_some())
    })?;
    launch_stand_in(client, &session_id_str, &block_id_str, exe)?;

    Ok(Row {
        block: block_id_str,
        session: newest.session_id.clone(),
        title,
        idle_secs,
        outcome: Fate::Suspended,
        reason: None,
    })
}

pub(crate) fn idle_with(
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
            if !block.is_terminal() {
                continue;
            }
            let block_id = BlockId::try_new(&block.id)?;
            let pane = PaneIndex::load(state, &block_id)?;
            let Some(newest) = pane.entries().first() else {
                continue;
            };
            let Some(records) = client.program_status(&rex_session, &block)? else {
                continue;
            };
            let pane_status = status::from_records(&records);
            if !matches!(pane_status, Status::Idle | Status::Done)
                || status::has_working_record(&records)
            {
                continue;
            }
            let Some(idle_age) = session::conversation_idle(&newest.transcript, now) else {
                continue;
            };
            if idle_age < threshold {
                continue;
            }
            let title = session::transcript_title(&newest.transcript).map_or_else(
                || session::UNTITLED.to_owned(),
                |title| session::sanitize(&title),
            );
            let processes = client.processes(&rex_session.id, &block.id)?;
            let Some(shell_pid) = underlying_shell(&processes) else {
                rows.push(Row {
                    block: block.id.clone(),
                    session: newest.session_id.clone(),
                    title,
                    idle_secs: Some(idle_age.as_secs()),
                    outcome: Fate::Skipped,
                    reason: Some("no underlying shell".to_owned()),
                });
                continue;
            };
            if let Err(error) = check_draft(client, &rex_session.id, &block.id, options.draft) {
                rows.push(Row {
                    block: block.id.clone(),
                    session: newest.session_id.clone(),
                    title,
                    idle_secs: Some(idle_age.as_secs()),
                    outcome: Fate::Skipped,
                    reason: Some(format!("{error:#}")),
                });
                continue;
            }
            if options.mode == Mode::DryRun {
                rows.push(Row {
                    block: block.id.clone(),
                    session: newest.session_id.clone(),
                    title,
                    idle_secs: Some(idle_age.as_secs()),
                    outcome: Fate::WouldSuspend,
                    reason: None,
                });
                continue;
            }
            let Some(foreground_pid) = processes.foreground.as_ref().map(|proc| proc.pid) else {
                continue;
            };
            stop_process_group(foreground_pid, shell_pid, options.grace, || {
                let current = client.processes(&rex_session.id, &block.id)?;
                Ok(own_shell(&current).is_some())
            })?;
            launch_stand_in(client, &rex_session.id, &block.id, exe)?;
            rows.push(Row {
                block: block.id.clone(),
                session: newest.session_id.clone(),
                title,
                idle_secs: Some(idle_age.as_secs()),
                outcome: Fate::Suspended,
                reason: None,
            });
        }
    }
    Ok(rows)
}

fn wait_or_check_idle(
    client: &mut Client,
    rex_session: &str,
    block_id: &str,
    busy: BusyPolicy,
) -> Result<()> {
    loop {
        let session = rawr_rex::Session {
            id: rex_session.to_owned(),
            label: String::new(),
        };
        let block = rawr_rex::Block {
            id: block_id.to_owned(),
            label: String::new(),
            flavor: String::new(),
        };
        let records = client
            .program_status(&session, &block)?
            .with_context(|| format!("pane {block_id} is no longer present in Rex"))?;
        let current = status::from_records(&records);
        let working_child = status::has_working_record(&records);
        if matches!(current, Status::Idle | Status::Done) && !working_child {
            return Ok(());
        }
        let busy_now = working_child || matches!(current, Status::Working) || current.needs_user();
        if busy == BusyPolicy::Wait && busy_now {
            thread::sleep(WAIT_POLL);
            continue;
        }
        bail!(
            "pane {block_id} is {}; rawr stopped nothing",
            if working_child {
                "Working"
            } else {
                current.word()
            }
        );
    }
}

fn check_draft(
    client: &mut Client,
    rex_session: &str,
    block_id: &str,
    policy: DraftPolicy,
) -> Result<()> {
    if policy == DraftPolicy::Force {
        return Ok(());
    }
    match client.capture_vt(rex_session, block_id) {
        Ok(vt) if has_prompt_draft(&vt) => Err(DraftRefused {
            block: block_id.to_owned(),
            reason: format!(
                "pane {block_id} has an unsent prompt draft; pass --force to suspend anyway"
            ),
        }
        .into()),
        Ok(_) => Ok(()),
        Err(error) => Err(DraftRefused {
            block: block_id.to_owned(),
            reason: format!(
                "could not read screen capture for pane {block_id} to check for unsent prompt draft ({error:#}); pass --force to suspend anyway"
            ),
        }
        .into()),
    }
}

#[cfg(test)]
mod tests;
