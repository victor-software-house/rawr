//! A client for the Rex server's control protocol.
//!
//! The Rex server documents the protocol itself: `GET /llms.txt` on its socket
//! describes it, and `GET /api/help` lists every method with the JSON Schema of
//! its arguments and result. The control connection is a WebSocket at
//! `/api/control` with the subprotocol `rex.control.v1`, and every message is
//! one JSON object. `rawr` speaks API revision 13 only.
//!
//! Nothing outside this crate sees WebSocket types.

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
