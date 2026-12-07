// The light chat: talks to the Muse gateway from Rust, so no website has to
// be loaded. Protocol from nikships/muse-cli (NOTICE.md in this folder).
pub mod auth;
pub mod chat;
pub mod conn;
pub mod error;
pub mod login;
pub mod ops;
pub mod proto;
pub mod routes;
pub mod service;

#[cfg(test)]
mod live;
