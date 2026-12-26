use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
#[serde(rename_all = "kebab-case")]
pub enum Reason {
    User,
    Deadline,
    LeaseLost,
    UiTimeout,
    UiDisconnected,
    SessionLost,
    Unavailable,
    Rejected,
    AuthenticationRejected,
    Unverified,
}
