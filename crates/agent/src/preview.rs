//! Request-local plans. File contents and command execution are never used.
use crate::Invocation;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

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
    pub changes: Vec<Change>,
    /// Only Native observations populate this field, aligned with changes.
    pub observed_modes: Vec<Option<u32>>,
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
fn chmod(executable: &Path) -> bool {
    let Ok(path) = fs::canonicalize(executable) else {
        return false;
    };
    if !fs::metadata(&path).is_ok_and(|metadata| metadata.is_file()) {
        return false;
    }
    [
        "/bin/chmod",
        "/usr/bin/chmod",
        "/run/current-system/sw/bin/chmod",
    ]
    .iter()
    .filter_map(|trusted| fs::canonicalize(trusted).ok())
    .any(|trusted| trusted == path)
}

fn native(inv: &Invocation, request_id: &str) -> Option<Preview> {
    if !chmod(&inv.executable) {
        return None;
    }
    let args: Vec<&str> = inv.arguments.iter().map(String::as_str).collect();
    let (value, target) = match args.as_slice() {
        [value, target] if !target.starts_with('-') => (*value, *target),
        ["--", value, target] | [value, "--", target] => (*value, *target),
        _ => return None,
    };
    let after = mode(value)?;
    let path = inv.cwd.join(target);
    let metadata = fs::symlink_metadata(&path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    Some(Preview {
        request_id: request_id.into(),
        source: Source::Native,
        warnings: vec![Warning::StateMayChange],
        changes: vec![Change {
            target: path.to_string_lossy().into_owned(),
            operation: Operation::Permissions {
                mode: format!("{after:04o}"),
            },
        }],
        observed_modes: vec![Some(metadata.permissions().mode() & 0o7777)],
    })
}
pub fn collect(inv: &Invocation, request_id: &str) -> Vec<Preview> {
    let mut previews = Vec::new();
    if let Some(preview) = native(inv, request_id) {
        previews.push(preview);
    }
    if let Some(plan) = &inv.plan
        && plan.validate().is_ok()
    {
        previews.push(Preview {
            request_id: request_id.into(),
            source: Source::Agent,
            warnings: vec![Warning::UnverifiedClaim],
            changes: plan.changes.clone(),
            observed_modes: vec![None; plan.changes.len()],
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
            observed_modes: vec![None; plan.changes.len()],
            changes: plan.changes.clone(),
        }))
    }
    pub fn into_preview(self) -> Preview {
        self.0
    }
}
#[cfg(test)]
mod tests;
