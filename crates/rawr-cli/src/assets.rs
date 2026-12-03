//! Embedded static assets included into the binary at build time.

/// The fixed part of `rawr.lua`: the binary probe, shared `run` helper, and
/// action registration loop.
pub(crate) const RAWR_LUA: &str = include_str!("assets/rawr.lua");
