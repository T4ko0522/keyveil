//! Request-local plans. File contents and command execution are never used.
use crate::Invocation;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
mod native;
mod service;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentPlan {
    pub changes: Vec<Change>,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Change {
    pub target: String,
    pub operation: Operation,
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Permissions { mode: String },
    Ownership { uid: Option<u32>, gid: Option<u32> },
    Remove,
    Service { action: ServiceAction },
}
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ServiceAction {
    Start,
    Stop,
    Restart,
    Reload,
    Enable,
    Disable,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Native,
    Agent,
    Provider { tool: String },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Warning {
    UnverifiedClaim,
    StateMayChange,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Preview {
    pub request_id: String,
    pub source: Source,
    pub warnings: Vec<Warning>,
    pub changes: Vec<PlannedChange>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedChange {
    pub target: String,
    pub operation: Operation,
    pub observed: Observation,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    Unobserved,
    File(FileState),
    Service(String),
}
impl Observation {
    pub fn file(&self) -> Option<FileState> {
        if let Self::File(file) = self {
            Some(*file)
        } else {
            None
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FileState {
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub size: u64,
    pub links: u64,
}
impl AgentPlan {
    fn unobserved(&self) -> Vec<PlannedChange> {
        self.changes
            .iter()
            .map(|change| PlannedChange {
                target: change.target.clone(),
                operation: change.operation.clone(),
                observed: Observation::Unobserved,
            })
            .collect()
    }
}
fn mode(value: &str) -> Option<u32> {
    if !(3..=4).contains(&value.len()) || !value.bytes().all(|b| (b'0'..=b'7').contains(&b)) {
        return None;
    }
    u32::from_str_radix(value, 8).ok()
}
impl AgentPlan {
    pub fn parse(json: &str) -> Result<Self, &'static str> {
        if json.len() > 16_384 {
            return Err("plan too large");
        }
        let plan: Self = serde_json::from_str(json).map_err(|_| "invalid plan")?;
        plan.validate()?;
        Ok(plan)
    }
    fn validate(&self) -> Result<(), &'static str> {
        if self.changes.is_empty() || self.changes.len() > 32 {
            return Err("invalid change count");
        }
        for change in &self.changes {
            if change.target.is_empty()
                || change.target.len() > 4096
                || change.target.chars().any(char::is_control)
            {
                return Err("invalid target");
            }
            match &change.operation {
                Operation::Permissions { mode: value } if mode(value).is_none() => {
                    return Err("invalid mode");
                }
                Operation::Ownership {
                    uid: None,
                    gid: None,
                } => return Err("missing ownership"),
                _ => (),
            }
        }
        Ok(())
    }
}
pub fn collect(inv: &Invocation, request_id: &str) -> Vec<Preview> {
    let mut previews = Vec::new();
    if let Some(preview) = native::collect(inv, request_id) {
        previews.push(preview);
    }
    if let Some(plan) = &inv.plan
        && plan.validate().is_ok()
    {
        previews.push(Preview {
            request_id: request_id.into(),
            source: Source::Agent,
            warnings: vec![Warning::UnverifiedClaim],
            changes: plan.unobserved(),
        });
    }
    previews
}
/// Issued by the request owner and echoed by a tool adapter, never deserialized from AI input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    request_id: String,
    executable: PathBuf,
    arguments: Vec<String>,
    cwd: PathBuf,
}
impl Binding {
    pub fn new(request_id: &str, inv: &Invocation) -> Self {
        Self {
            request_id: request_id.into(),
            executable: inv.executable.clone(),
            arguments: inv.arguments.clone(),
            cwd: inv.cwd.clone(),
        }
    }
}
/// Implemented by trusted tool integrations after consuming their generated output.
/// Agent JSON cannot implement an adapter or authenticate a tool origin.
pub trait ProviderAdapter {
    fn tool(&self) -> &str;
    fn generated_for(&self) -> &Binding;
    fn plan(&self) -> &AgentPlan;
}
pub struct ProviderPlan(Preview);
impl ProviderPlan {
    pub fn bind(expected: &Binding, adapter: &impl ProviderAdapter) -> Option<Self> {
        let tool = adapter.tool();
        if expected != adapter.generated_for()
            || expected.request_id.is_empty()
            || tool.is_empty()
            || tool.len() > 128
            || tool.chars().any(char::is_control)
        {
            return None;
        }
        let plan = adapter.plan();
        plan.validate().ok()?;
        Some(Self(Preview {
            request_id: expected.request_id.clone(),
            source: Source::Provider { tool: tool.into() },
            warnings: vec![Warning::StateMayChange],
            changes: plan.unobserved(),
        }))
    }
    pub fn into_preview(self) -> Preview {
        self.0
    }
}
#[cfg(test)]
mod tests;
