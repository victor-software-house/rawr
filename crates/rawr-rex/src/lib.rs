//! Rex WebSocket control protocol client for
//! [rawr](https://github.com/victor-software-house/rawr).
//!
//! The Rex server documents its control protocol through `GET /llms.txt` and
//! `GET /api/help` on its Unix socket. The control connection is a WebSocket
//! at `/api/control` with subprotocol `rex.control.v1`, carrying one JSON
//! object per frame. `rawr-rex` speaks API revision 13 only and keeps
//! WebSocket transport types private to this crate.
//!
//! ## Quick start
//!
//! Connect to the local Rex server and list live sessions and their terminal
//! blocks:
//!
//! ```no_run
//! use rawr_rex::{Client, Endpoint};
//!
//! let endpoint = Endpoint::from_environment()?;
//! let mut client = Client::connect(&endpoint)?;
//! for session in client.sessions()? {
//!     let blocks = client.blocks(&session)?;
//!     println!("{}: {} blocks", session.id, blocks.len());
//! }
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! Inspect a VT screen capture for an unsent Claude Code prompt draft (dim
//! `ESC[2m` suggestions are ignored, while unstyled user text returns `true`):
//!
//! ```
//! use rawr_rex::has_prompt_draft;
//!
//! let dim_suggestion = "────────\n❯ \x1b[2mTry asking about tests\x1b[0m\n────────\n";
//! assert!(!has_prompt_draft(dim_suggestion));
//!
//! let unsent_draft = "────────\n❯ refactor the parser\n────────\n";
//! assert!(has_prompt_draft(unsent_draft));
//! ```
//!
//! ## Modules
//!
//! | Module | Responsibility |
//! |:--|:--|
//! | [`client`] | Unix-socket WebSocket [`Client`], [`Endpoint`] resolution, and request/response RPC |
//! | [`control`] | Window, tab, layer, focus, process inspection, input typing, and VT capture calls |
//! | [`events`] | Blocking event stream for block and Program Status Protocol updates |
//! | [`go`] | Focus and reveal the pane that recorded a Claude session in the Rex app |
//! | [`index`] | Prune stale pane index files after a full Rex block listing |
//! | [`prompt`] | SGR-aware VT prompt-box draft detection ([`has_prompt_draft`]) |
//! | [`protocol`] | Revision-13 request, response, [`Session`], [`Block`], and [`StatusRecord`] types |
//! | [`status`] | Status table rows built from Program Status Protocol records |
//! | `fake` | In-process scripted fake Rex server (`fake-server` feature) |
//!
//! ## Cargo features
//!
//! | Feature | Default | Enables |
//! |:--|:--|:--|
//! | `fake-server` | no | Exposes the `fake` module, an in-process Unix-socket WebSocket server for scripted integration tests |

#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(any(test, feature = "fake-server"))]
mod assets;
pub mod client;
pub mod control;
pub mod events;
#[cfg(any(test, feature = "fake-server"))]
#[cfg_attr(docsrs, doc(cfg(feature = "fake-server")))]
pub mod fake;
pub mod go;
pub mod index;
pub mod prompt;
pub mod protocol;
pub mod status;
#[cfg(test)]
mod tests;

pub use client::{Client, Endpoint, session_is_gone};
pub use control::{
    Input, Key, Layer, LayerBlock, NewTab, Process, Processes, Size, TabFocus, View, Window,
};
pub use prompt::has_prompt_draft;
pub use protocol::{Block, BlockReason, Session, State, StatusRecord};
