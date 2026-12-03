//! Core domain logic for [rawr](https://github.com/victor-software-house/rawr):
//! pane indexes, Claude Code session discovery, transcript facts parsing,
//! search catalog, configuration, setup helpers, and daemon wire protocol
//! types.
//!
//! `rawr-core` sits at the base of the workspace and carries no WebSocket,
//! terminal UI, syntax highlighting, or CLI dependencies. Sibling crates build
//! on these types for Rex transport (`rawr-rex`), the shared Unix-socket
//! daemon (`rawr-daemon`), and the Ratatui interface (`rawr-app`).
//!
//! ## Quick start
//!
//! Parse and validate a Rex block ID, a Claude session UUID, and a positive
//! duration string as configured in `config.yaml`:
//!
//! ```
//! use std::time::Duration;
//!
//! use rawr_core::config::parse_positive_duration;
//! use rawr_core::index::BlockId;
//! use rawr_core::session::SessionId;
//!
//! let block = BlockId::try_new("block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08")?;
//! assert_eq!(block.as_str(), "0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08");
//! assert_eq!(
//!     block.file_name(),
//!     "0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08.json"
//! );
//!
//! let session: SessionId = "11111111-2222-4333-8444-555555555555".parse()?;
//! assert_eq!(session.as_str(), "11111111-2222-4333-8444-555555555555");
//!
//! let idle = parse_positive_duration("24h")?;
//! assert_eq!(idle, Duration::from_hours(24));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! ## Modules
//!
//! | Module | Responsibility |
//! |:--|:--|
//! | [`catalog`] | Local Claude Code `history.jsonl` search index and prompt snippets |
//! | [`config`] | Typed `$XDG_CONFIG_HOME/rawr/config.yaml` schema and duration parser |
//! | [`facts`] | Reverse-paginated transcript reader for turns, tokens, tools, and files |
//! | [`index`] | One-JSON-file-per-block pane index under `$XDG_STATE_HOME/rawr/` |
//! | [`memory`] | Platform allocator page reclamation after cache eviction or hibernation |
//! | [`protocol`] | Newline-delimited JSON messages shared by daemon and terminal windows |
//! | [`session`] | Session UUIDs, live process detection, titles, and conversation idle age |
//! | [`setup`] | Idempotent Claude Code hook and Rex `rawr.lua` module installers |
//! | [`shell`] | Static detection of file paths written by shell commands |
//! | [`status`] | Program Status Protocol vocabulary and state-only session listings |
//!
//! ## Storage and protocol invariants
//!
//! - The pane index stores one JSON file per live Rex block under
//!   `$XDG_STATE_HOME/rawr/` (default `~/.local/state/rawr/`), newest session
//!   first.
//! - [`protocol`] carries newline-delimited JSON objects over the daemon Unix
//!   socket (`daemon.sock`), gated by [`protocol::PROTOCOL`].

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
