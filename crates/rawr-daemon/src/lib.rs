//! Shared Unix-socket daemon, Rex live feed, bounded LRU transcript cache,
//! and headless session resume for `rawr`.

pub mod actions;
pub mod cache;
pub mod feed;
pub mod link;
pub mod resume;
pub mod server;
pub mod suspend;

pub use server::run as serve;
