//! Shared Unix-socket daemon, Rex live feed, bounded LRU transcript cache,
//! headless session resume, and idle session suspension for
//! [rawr](https://github.com/victor-software-house/rawr).
//!
//! `rawr-daemon` isolates every background thread, Unix socket listener, Rex
//! event feed, and process-group teardown routine behind clean Rust APIs used
//! by both `rawr-app` (interactive windows) and `rawr-cli` (headless commands).
//!
//! ## Quick start
//!
//! Parse a suspension target (either a Claude session UUID or a Rex block ID)
//! and validate a binary path before typing `<exe> --startup` into a pane:
//!
//! ```
//! use std::path::Path;
//!
//! use rawr_daemon::suspend::Target;
//! use rawr_daemon::suspend::teardown::startup_command_line;
//!
//! let target: Target = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08".parse()?;
//! assert!(matches!(target, Target::Block(_)));
//!
//! let line = startup_command_line(Path::new("/opt/homebrew/bin/rawr"));
//! assert_eq!(line.as_deref(), Some("/opt/homebrew/bin/rawr --startup"));
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Run the daemon, resume a session headlessly, or suspend idle panes:
//!
//! ```no_run
//! use std::time::Duration;
//!
//! use rawr_daemon::{resume, serve, suspend};
//!
//! // Serve the shared Unix socket until the last client disconnects or exits.
//! serve()?;
//!
//! // Headlessly resume a session in its recorded pane (or a new tab).
//! let session: resume::SessionId = "11111111-2222-4333-8444-555555555555".parse()?;
//! let resumed = resume::run(
//!     &session,
//!     &resume::Asked::Recorded,
//!     resume::Focus::Keep,
//!     None,
//! )?;
//! println!("{}", resumed.line());
//!
//! // Preview panes idle for at least 24 hours without signalling any process.
//! let options = suspend::Options {
//!     busy: suspend::BusyPolicy::Refuse,
//!     draft: suspend::DraftPolicy::Skip,
//!     mode: suspend::Mode::DryRun,
//!     grace: Duration::from_secs(5),
//! };
//! let rows = suspend::idle(Duration::from_hours(24), options)?;
//! println!("{} candidates", rows.len());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! ## Architecture
//!
//! - **Constant-thread daemon (`O(1)`)**: [`server`] multiplexes all connected
//!   client sockets on one `poll` loop backed by a fixed pool of shared
//!   workers, regardless of how many Rex panes run `rawr --startup`.
//! - **Visibility gating and LRU eviction**: idle stand-in clients receive no
//!   pane snapshots while hidden, closed-session scans pause when no full
//!   window is open, and [`cache`] evicts parsed transcripts and reclaims freed
//!   heap pages once every client goes idle.
//! - **Safe idle suspension**: [`suspend`] refuses busy panes, non-Claude
//!   foreground processes, nested or missing pane shells, and unsent prompt
//!   drafts before signalling a foreground process group.
//!
//! ## Modules
//!
//! | Module | Responsibility |
//! |:--|:--|
//! | [`actions`] | Rex app navigation and floating-window handover actions executed by the daemon |
//! | [`cache`] | Bounded LRU transcript cache and condition-variable gate for closed-session scans |
//! | [`feed`] | Live Rex event stream and pane-index merger feeding pane snapshots |
//! | [`link`] | Client-side daemon connection, autostart, protocol negotiation, and reconnection |
//! | [`resume`] | Headless single-session (`resume::run`) and batch (`resume::all`) session resume |
//! | [`server`] | Single-process daemon listener (`serve`), socket multiplexer, workers, and opt-in auto-suspend |
//! | [`suspend`] | On-demand and batch idle suspension plus safe process-group [`suspend::teardown`] |

pub mod actions;
pub mod cache;
pub mod feed;
pub mod link;
pub mod resume;
pub mod server;
pub mod suspend;

pub use server::run as serve;
