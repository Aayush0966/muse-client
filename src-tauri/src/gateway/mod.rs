// The light chat: talks to the Muse gateway from Rust, so no website has to
// be loaded. Protocol from nikships/muse-cli (NOTICE.md in this folder).
pub(crate) mod apptools;
pub mod auth;
pub(crate) mod call;
pub mod chat;
pub mod conn;
mod dictation;
pub mod error;
pub mod login;
mod open_tabs;
pub mod ops;
pub(crate) mod progress;
pub mod proto;
pub mod routes;
pub(crate) mod rules;
pub mod service;
pub(crate) mod signin;
mod usage;

#[cfg(test)]
mod live;
