//! Core domain logic for `rawr`: pane indexes, Claude Code session discovery,
//! transcript facts parsing, search catalog, configuration, setup helpers, and
//! daemon wire protocol types.

pub mod catalog;
pub mod config;
pub mod facts;
pub mod index;
pub mod memory;
pub mod protocol;
pub mod session;
pub mod setup;
pub mod shell;
pub mod status;
