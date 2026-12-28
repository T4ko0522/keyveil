//! Dedicated display service. A request owns one UI, session and terminal connection.
mod client;
mod gate;
pub(crate) mod server;
mod submission;
mod wire;
pub(super) use client::open;
pub(super) use submission::Submission;
