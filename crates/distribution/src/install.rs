//! The target paths come solely from the build, never from a user-supplied manifest.
use crate::{
    Config, host,
    plan::{Plan, RECEIPT, WANTS},
};
use keyveil_core::executable::open_config;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    config: Config,
    hashes: BTreeMap<String, String>,
    directories: Vec<PathBuf>,
}

fn hash(path: &str) -> io::Result<String> {
    let mut digest = Sha256::new();
    io::copy(&mut open_config(Path::new(path))?, &mut digest)?;
    Ok(format!("{:x}", digest.finalize()))
}

fn vacant(path: &str) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            format!("refusing to replace {path}"),
        )),
    }
}

fn directory(path: &Path, created: &mut Vec<PathBuf>) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        directory(parent, created)?;
    }
    match fs::symlink_metadata(path) {
        Ok(m) if m.is_dir() && m.uid() == 0 && m.mode() & 0o022 == 0 => Ok(()),
        Ok(_) => Err(io::Error::other(format!(
            "unsafe directory {}",
            path.display()
        ))),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            fs::create_dir(path)?;
            created.push(path.to_owned());
            fs::set_permissions(path, fs::Permissions::from_mode(0o755))
        }
        Err(e) => Err(e),
    }
}

fn clean_directories(created: &[PathBuf]) {
    // Never remove other files, dedicated accounts or key material.
    for path in created.iter().rev() {
        let _ = fs::remove_dir(path);
    }
}

#[derive(Default)]
struct Transaction {
    created: Vec<String>,
    directories: Vec<PathBuf>,
}

impl Transaction {
    fn write(&mut self, path: &str, mut source: impl io::Read, mode: u32) -> io::Result<()> {
        let parent = Path::new(path).parent().ok_or(io::ErrorKind::InvalidData)?;
        directory(parent, &mut self.directories)?;
        let mut file = File::options()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        self.created.push(path.into());
        io::copy(&mut source, &mut file)?;
        file.set_permissions(fs::Permissions::from_mode(mode))?;
        file.sync_all()
    }

    fn stage(&mut self, config: Config, plan: &Plan) -> io::Result<()> {
        for path in &plan.payload {
            let mode = if path.starts_with("/opt/keyveil/bin/") {
                0o755
            } else {
                0o644
            };
            self.write(path, host::payload(path)?, mode)?;
        }
        for (path, content) in &plan.text {
            self.write(path, content.as_bytes(), 0o644)?;
        }
        let mut hashes = BTreeMap::new();
        for path in plan.files() {
            hashes.insert(path.clone(), hash(path)?);
        }
        let uid = config.uid;
        directory(Path::new(WANTS), &mut self.directories)?;
        let receipt = serde_json::to_vec(&Receipt {
            config,
            hashes,
            directories: self.directories.clone(),
        })?;
        self.write(RECEIPT, receipt.as_slice(), 0o600)?;
        host::provision(plan, uid)?;
        for name in plan.sockets() {
            let link = format!("{WANTS}{name}");
            symlink(format!("../{name}"), &link)?;
            self.created.push(link);
        }
        Ok(())
    }

    fn rollback(self) -> io::Result<()> {
        let mut result = Ok(());
        for path in self.created.iter().rev() {
            result = result.and(fs::remove_file(path));
        }
        clean_directories(&self.directories);
        result.and(host::reload())
    }
}

pub fn install(path: &Path) -> io::Result<()> {
    let _lock = host::require_root()?;
    let config = Config::read(open_config(path)?)?;
    let plan = Plan::new(&config, host::proxy())?;
    vacant(RECEIPT)?;
    for file in plan.files() {
        vacant(file)?;
    }
    for name in plan.sockets() {
        vacant(&format!("{WANTS}{name}"))?;
    }
    host::preflight(&config, &plan)?;
    directory(Path::new("/var/lib/keyveil-services"), &mut Vec::new())?;
    let mut transaction = Transaction::default();
    let result = match transaction.stage(config, &plan) {
        Err(error) => Err(error),
        Ok(()) => match host::start(&plan) {
            Ok(()) => Ok(()),
            Err(start) => {
                // A partially activated socket may already own running instances.
                // Preserve the complete installation if shutdown is not confirmed.
                host::stop(&plan).map_err(|stop| io::Error::other(format!(
                    "{start}, {stop}. Files retained. Resolve the systemd error and run services uninstall"
                )))?;
                Err(start)
            }
        },
    };
    if let Err(error) = result {
        if let Err(e) = transaction.rollback() {
            return Err(io::Error::other(format!("{error}, rollback failed: {e}")));
        }
        return Err(error);
    }
    println!("Installed Keyveil sockets. Check 'keyveil integrations' as the desktop user.");
    Ok(())
}

pub fn uninstall() -> io::Result<()> {
    let _lock = host::require_root()?;
    let receipt: Receipt = serde_json::from_reader(open_config(Path::new(RECEIPT))?)?;
    let plan = Plan::new(&receipt.config, host::proxy())?;
    for path in plan.files() {
        if receipt.hashes.get(path) != Some(&hash(path)?) {
            return Err(io::Error::other(format!(
                "refusing to remove modified file {path}"
            )));
        }
    }
    for name in plan.sockets() {
        if fs::read_link(format!("{WANTS}{name}"))? != Path::new(&format!("../{name}")) {
            return Err(io::Error::other(format!("modified socket link: {name}")));
        }
    }
    host::stop(&plan)?;
    for name in plan.sockets() {
        fs::remove_file(format!("{WANTS}{name}"))?;
    }
    for path in plan.files() {
        fs::remove_file(path)?;
    }
    fs::remove_file(RECEIPT)?;
    clean_directories(&receipt.directories);
    host::reload()?;
    println!("Removed Keyveil services. Service accounts and key stores were retained.");
    Ok(())
}
