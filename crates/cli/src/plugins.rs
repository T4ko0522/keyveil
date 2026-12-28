//! Only the links in our private PATH directory are managed here.
//! Service authorization and credential policy stay with the system packages.
use keyveil_core::{Config, xdg_dir};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use std::{
    collections::BTreeMap,
    env, fs, io,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
};

type Links = BTreeMap<String, PathBuf>;

fn executable(path: &Path) -> bool {
    path.metadata()
        .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

pub(super) fn run(args: &[String]) -> io::Result<u8> {
    let apply = match args {
        [op] if op == "list" => false,
        [op] if op == "apply" => true,
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    let config = Config::load()?.plugins;
    let base = xdg_dir("XDG_DATA_HOME", ".local/share")?;
    let bin = base.join("current/bin");
    let prefix = env::current_exe()?
        .parent()
        .and_then(Path::parent)
        .ok_or(io::ErrorKind::InvalidData)?
        .join("libexec/keyveil/plugins");
    let image = env::var_os("KEYVEIL_APPIMAGE")
        .map(fs::canonicalize)
        .transpose()?;
    let mut links = Links::new();
    let mut missing = false;
    if !apply {
        println!("PLUGIN\tENABLED\tSTATUS");
    }
    for (id, enabled, names) in [
        ("ssh", config.ssh.enable, &["ssh"][..]),
        ("nh", config.nh.enable, &["nh"]),
        ("age", config.age.enable, &["age-plugin-yubikey"]),
        (
            "pkcs11",
            config.pkcs11.enable,
            &["pkcs11-tool", "yubico-piv-tool"],
        ),
    ] {
        let mut available = true;
        let mut active = true;
        let mut present = false;
        for &name in names {
            let tool = prefix.join(id).join("bin").join(name);
            available &= executable(&tool);
            let target = image.as_ref().unwrap_or(&tool);
            let link = bin.join(name);
            present |= link.is_symlink();
            active &= fs::read_link(link).as_ref().ok() == Some(target);
            if enabled {
                links.insert(name.into(), target.clone());
            }
        }
        if apply {
            if enabled && !available {
                eprintln!("{id}: unavailable in this package");
                missing = true;
            }
        } else {
            let status = match (enabled, available, active, present) {
                (false, _, _, false) => "disabled",
                (true, false, _, _) => "unsupported",
                (true, true, true, _) => "active",
                _ => "pending",
            };
            println!("{id}\t{}\t{status}", if enabled { "yes" } else { "no" });
        }
    }
    if missing {
        return Ok(1);
    }
    if apply && let Err(err) = activate(&base, &links) {
        eprintln!("keyveil plugins: {}: {err}", bin.display());
        return Ok(1);
    }
    Ok(0)
}

// Refuse to replace directories containing unrelated files or edited links.
fn owned(dir: &Path) -> io::Result<Links> {
    let invalid = io::ErrorKind::InvalidData;
    if !dir.symlink_metadata()?.is_dir()
        || !dir.join("bin").symlink_metadata()?.is_dir()
        || !dir.join("links.json").symlink_metadata()?.is_file()
        || fs::read_dir(dir)?.count() != 2
    {
        return Err(invalid.into());
    }
    let links: Links = serde_json::from_slice(&fs::read(dir.join("links.json"))?)?;
    let mut actual = Links::new();
    for entry in fs::read_dir(dir.join("bin"))? {
        let entry = entry?;
        actual.insert(
            entry.file_name().into_string().map_err(|_| invalid)?,
            fs::read_link(entry.path())?,
        );
    }
    if links != actual {
        return Err(invalid.into());
    }
    Ok(links)
}

fn activate(base: &Path, links: &Links) -> io::Result<()> {
    fs::create_dir_all(base)?;
    let lock = fs::File::open(base)?;
    lock.lock()?;
    let current = base.join("current");
    let flags = match current.symlink_metadata() {
        Ok(_) if owned(&current)? == *links => return Ok(()),
        Ok(_) => RenameFlags::EXCHANGE,
        Err(e) if e.kind() == io::ErrorKind::NotFound && links.is_empty() => return Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => RenameFlags::NOREPLACE,
        Err(e) => return Err(e),
    };
    let stage = base.join(format!(".apply-{}", std::process::id()));
    fs::create_dir(&stage)?;
    let result = (|| -> io::Result<()> {
        fs::create_dir(stage.join("bin"))?;
        for (name, target) in links {
            symlink(target, stage.join("bin").join(name))?;
        }
        fs::write(stage.join("links.json"), serde_json::to_vec(links)?)?;
        renameat_with(CWD, &stage, CWD, &current, flags)?;
        Ok(())
    })();
    if result.is_err() || flags == RenameFlags::EXCHANGE {
        fs::remove_dir_all(stage)?;
    }
    result
}
