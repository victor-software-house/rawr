//! Consolidated CLI integration test suite for `rawr`.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "integration tests fail fast on broken fixtures or subprocess setups"
)]

mod cli;
mod common;
