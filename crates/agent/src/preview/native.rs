use super::{
    FileState, Invocation, Observation, Operation, PlannedChange, Preview, ServiceAction, Source,
    Warning, mode, service,
};
use std::{collections::HashSet, fs, os::unix::fs::MetadataExt, path::Path};

// Multicall builds share one canonical path, but dispatch according to argv[0].
fn program(executable: &Path) -> Option<&str> {
    let name = executable.file_name()?.to_str()?;
    let actual = fs::canonicalize(executable).ok()?;
    use keyveil_core::host::Program;
    let expected = match name {
        "chmod" => Program::Chmod,
        "chown" => Program::Chown,
        "chgrp" => Program::Chgrp,
        "rm" => Program::Rm,
        "systemctl" => Program::Systemctl,
        _ => return None,
    };
    let known = fs::canonicalize(expected.path()).is_ok_and(|path| path == actual);
    (known && actual.is_file()).then_some(name)
}

// A numeric user name can shadow an ID. Only '+' makes the ID unambiguous.
fn id(s: &str) -> Option<u32> {
    let digits = s.strip_prefix('+')?;
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok().filter(|v| *v != u32::MAX)
}

fn operation(name: &str, value: &str) -> Option<Operation> {
    Some(match name {
        "chmod" => Operation::Permissions {
            mode: format!("{:04o}", mode(value)?),
        },
        "chgrp" => Operation::Ownership {
            uid: None,
            gid: Some(id(value)?),
        },
        "chown" => {
            let (uid, gid) = match value.split_once(':') {
                None => (Some(id(value)?), None),
                Some(("", g)) => (None, Some(id(g)?)),
                Some((u, g)) => (Some(id(u)?), Some(id(g)?)),
            };
            Operation::Ownership { uid, gid }
        }
        _ => return None,
    })
}

fn operands<'a>(name: &str, args: &'a [String]) -> Option<(Operation, &'a [String])> {
    if name == "rm" {
        let rest = match args.first()?.as_str() {
            "-f" | "--force" => &args[1..],
            _ => args,
        };
        let targets = if rest.first()?.as_str() == "--" {
            &rest[1..]
        } else {
            if rest.iter().any(|s| s.starts_with('-')) {
                return None;
            }
            rest
        };
        return (1..=32)
            .contains(&targets.len())
            .then_some((Operation::Remove, targets));
    }
    let (value, targets) = match args {
        [v, t] if !t.starts_with('-') => (v, &args[1..]),
        [sep, v, _] if sep == "--" => (v, &args[2..]),
        [v, sep, _] if sep == "--" => (v, &args[2..]),
        _ => return None,
    };
    Some((operation(name, value)?, targets))
}

pub(super) fn unit_change(
    args: &[String],
    read: impl FnOnce(&str) -> Option<String>,
) -> Option<PlannedChange> {
    let [verb, unit] = args else { return None };
    let action = match verb.as_str() {
        "start" => ServiceAction::Start,
        "stop" => ServiceAction::Stop,
        "restart" => ServiceAction::Restart,
        "reload" => ServiceAction::Reload,
        _ => return None,
    };
    Some(PlannedChange {
        target: unit.clone(),
        operation: Operation::Service { action },
        observed: Observation::Service(read(unit)?),
    })
}

fn files(name: &str, inv: &Invocation) -> Option<Vec<PlannedChange>> {
    let (operation, targets) = operands(name, &inv.arguments)?;
    let mut paths = HashSet::new();
    let mut changes = Vec::with_capacity(targets.len());
    for target in targets {
        let path = inv.cwd.join(target);
        let meta = fs::symlink_metadata(&path).ok()?;
        if !meta.is_file() {
            return None;
        }
        if targets.len() > 1 && !paths.insert(fs::canonicalize(&path).ok()?) {
            return None;
        }
        changes.push(PlannedChange {
            target: path.to_str()?.into(),
            operation: operation.clone(),
            observed: Observation::File(FileState {
                mode: meta.mode() & 0o7777,
                uid: meta.uid(),
                gid: meta.gid(),
                size: meta.len(),
                links: meta.nlink(),
            }),
        });
    }
    Some(changes)
}

pub(super) fn collect(inv: &Invocation, request_id: &str) -> Option<Preview> {
    let changes = match program(&inv.executable)? {
        "systemctl" => vec![unit_change(&inv.arguments, service::current)?],
        name => files(name, inv)?,
    };
    Some(Preview {
        request_id: request_id.into(),
        source: Source::Native,
        warnings: vec![Warning::StateMayChange],
        changes,
    })
}
