//! Verify the production launch state machine without desktop or process dependencies.
extern crate self as keyveil_agent;
extern crate self as keyveil_core;
extern crate self as keyveil_history;

#[path = "../../../../crates/agent/src/gate.rs"]
mod gate;
#[path = "../../../../crates/core/src/outcome.rs"]
mod outcome;
#[path = "../../../../crates/history/src/reason.rs"]
mod reason;
pub use gate::{AuthenticationState, ExecutionState, LaunchGate};
pub use outcome::Outcome;
pub use reason::Reason;

#[allow(dead_code)]
#[path = "../../../../crates/cli/src/execution/lifecycle.rs"]
mod lifecycle;
