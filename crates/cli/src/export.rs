//! Render opt-in configuration for the binaries installed beside this CLI.
//! Never launch a helper or edit the caller's service or Git settings.
use std::{
    env,
    io::{self, Write},
    os::unix::fs::PermissionsExt,
};

const UNIT: &str = include_str!("../../../systemd/keyveild.service");

pub(super) fn write(kind: &str, out: &mut impl Write) -> io::Result<()> {
    let binary = match kind {
        "git-signing" => "keyveil-gpg",
        "systemd" => "keyveild",
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    };
    if kind == "git-signing" {
        let gpg = sibling("keyveil-gpg")?;
        let ssh = sibling("keyveil-ssh-keygen")?;
        writeln!(
            out,
            "[gpg \"openpgp\"]\n\tprogram = \"{}\"\n[gpg \"ssh\"]\n\tprogram = \"{}\"",
            quoted(&gpg)?,
            quoted(&ssh)?
        )?;
        return Ok(());
    }
    let path = sibling(binary)?;
    crate::session::service_path(&path)?;
    let (before, after) = UNIT
        .split_once("\nExecStart=keyveild\n")
        .ok_or(io::ErrorKind::InvalidData)?;
    writeln!(out, "{before}")?;
    if env::var_os("KEYVEIL_APPIMAGE").is_some() {
        writeln!(out, "Environment=APPIMAGE_EXTRACT_AND_RUN=1")?;
    }
    write!(out, "ExecStart=\"{}\"\n{after}", path.display())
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
