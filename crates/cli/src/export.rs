//! Render opt-in configuration for the binaries installed beside this CLI.
//! Never launch a helper or edit the caller's service or Git settings.
use keyveil_core::{executable::pin, host::Program};
use std::{
    borrow::Cow,
    env,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
    path::Path,
};

const UNIT: &str = include_str!("../../../systemd/keyveild.service");

fn daemon_unit(path: &Path, appimage: bool) -> io::Result<Cow<'static, str>> {
    let askpass = Program::AiAskpass.path();
    if appimage || path != askpass.with_file_name("keyveild") {
        return Ok(Cow::Borrowed(UNIT));
    }
    // Only the administrator-installed AI Sudo pair needs to inspect the
    // presenting CLI in /proc. Filesystem namespacing in a user unit also
    // isolates its user namespace, preventing that peer check.
    pin(&env::current_exe()?)?;
    pin(path)?;
    pin(askpass)?;
    let (before, after) = UNIT
        .split_once("PrivateTmp=true\nProtectSystem=strict\nProtectHome=read-only\n")
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(Cow::Owned(format!(
        "{before}Environment=TMPDIR=%t/keyveil
RestrictNamespaces=yes
SystemCallFilter=@system-service
SystemCallFilter=~ptrace process_vm_readv process_vm_writev pidfd_getfd
{after}"
    )))
}

pub(super) fn write(kind: &str, out: &mut impl Write) -> io::Result<()> {
    if kind == "git-signing" {
        let gpg = sibling("keyveil-gpg")?;
        let ssh = sibling("keyveil-ssh-keygen")?;
        if env::var_os("KEYVEIL_APPIMAGE").is_some() {
            writeln!(
                out,
                "# Without FUSE, set APPIMAGE_EXTRACT_AND_RUN=1 in the environment that launches Git.\n# Example: APPIMAGE_EXTRACT_AND_RUN=1 git commit -S"
            )?;
        }
        writeln!(
            out,
            "[gpg \"openpgp\"]\n\tprogram = \"{}\"\n[gpg \"ssh\"]\n\tprogram = \"{}\"",
            quoted(&gpg)?,
            quoted(&ssh)?
        )?;
        return Ok(());
    }
    if kind != "systemd" {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = sibling("keyveild")?;
    crate::session::service_path(&path)?;
    let appimage = env::var_os("KEYVEIL_APPIMAGE").is_some();
    let unit = daemon_unit(&path, appimage)?;
    let (before, reload) = unit
        .split_once("\nExecStart=keyveild\n")
        .ok_or(io::ErrorKind::InvalidData)?;
    let (reload, after) = reload
        .split_once(" -- keyveild ")
        .ok_or(io::ErrorKind::InvalidData)?;
    writeln!(out, "{before}")?;
    if appimage {
        writeln!(out, "Environment=APPIMAGE_EXTRACT_AND_RUN=1")?;
    }
    write!(out, "ExecStart=\"{}\"\n{reload}", path.display())?;
    if appimage {
        // The transient reload service does not inherit the unit's environment.
        write!(out, " --setenv=APPIMAGE_EXTRACT_AND_RUN=1")?;
    }
    write!(out, " -- \"{}\" {after}", path.display())
}

/// A hook must still be able to invoke the CLI after this process exits.
pub(super) fn cli_path() -> io::Result<keyveil_agent::setup::Launcher> {
    use keyveil_agent::setup::Launcher;
    if env::var_os("KEYVEIL_APPIMAGE").is_some() {
        sibling("keyveil").map(Launcher::AppImage)
    } else {
        env::current_exe().map(Launcher::Native)
    }
}

fn sibling(binary: &str) -> io::Result<std::path::PathBuf> {
    // The executable inside an AppImage disappears when the runtime unmounts it.
    let appimage = env::var_os("KEYVEIL_APPIMAGE");
    let path = if let Some(image) = &appimage {
        let image = std::path::PathBuf::from(image).canonicalize()?;
        let link = image.with_file_name(binary);
        if !link.is_symlink() || link.canonicalize()? != image {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        link
    } else {
        env::current_exe()?.with_file_name(binary)
    };
    let metadata = path.metadata()?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o111 == 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    quoted(&path)?;
    Ok(path)
}

fn quoted(path: &std::path::Path) -> io::Result<String> {
    let name = path
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(io::ErrorKind::InvalidData)?;
    Ok(name.replace('\\', "\\\\").replace('"', "\\\""))
}
