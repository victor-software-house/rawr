//! Rex-backed pruning of stale pane index files.

use std::collections::HashSet;
use std::path::Path;
use std::time::SystemTime;

use anyhow::Result;
use rawr_core::index::{self, BlockId, MTIME_SLACK};

use crate::{Client, Endpoint, session_is_gone};

/// Every block the Rex server currently has. Fails if any listing fails, so a
/// partial answer never counts as the whole server.
///
/// # Errors
///
/// Fails when connecting to Rex or listing any session's blocks fails.
pub fn live_blocks() -> Result<HashSet<BlockId>> {
    let mut client = Client::connect(&Endpoint::from_environment()?)?;
    let mut blocks = HashSet::new();
    for session in client.sessions()? {
        let listed = match client.blocks(&session) {
            Ok(listed) => listed,
            Err(error) if session_is_gone(&error) => continue,
            Err(error) => return Err(error),
        };
        for block in listed {
            blocks.insert(BlockId::try_new(&block.id)?);
        }
    }
    Ok(blocks)
}

/// Deletes the index files under `dir` for blocks the Rex server no longer has.
///
/// Files written after the listing began (less [`MTIME_SLACK`]) are preserved
/// so a concurrent `record` call survives.
///
/// # Errors
///
/// Fails when querying Rex or removing stale index files fails.
pub fn prune(dir: &Path) -> Result<()> {
    let listed = SystemTime::now()
        .checked_sub(MTIME_SLACK)
        .unwrap_or(SystemTime::UNIX_EPOCH);
    let live = live_blocks()?;
    index::prune_except(dir, &live, listed)
}
