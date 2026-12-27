//! Shared event processing for the native banner and offline replay.
//! Parsing, match decisions and counters have no UI, audio or socket dependencies.

pub mod game_log;
mod match_tracker;
pub mod parser;
pub mod session;

pub use match_tracker::{Change, MatchTracker};
