// The light chat: talks to the Muse gateway from Rust, so no website has to
// be loaded. Protocol from nikships/muse-cli (NOTICE.md in this folder).
mod apptools;
pub mod auth;
pub mod channel;
pub mod chat;
pub mod conn;
mod dictation;
pub mod error;
pub mod login;
pub mod ops;
mod progress;
pub mod proto;
pub mod routes;
pub mod service;
pub(crate) mod signin;
pub(crate) mod tally;
mod usage;

#[cfg(test)]
mod live;
