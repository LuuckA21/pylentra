#![cfg_attr(
    not(test),
    deny(clippy::unwrap_used, clippy::expect_used, clippy::panic)
)]

pub mod error;
pub mod export;
mod keep;
pub mod known_hosts;
pub mod model;
pub(crate) mod pattern;
pub mod secrets;
pub mod snippets;
pub mod ssh;
pub mod ssh_config;
pub mod store;
