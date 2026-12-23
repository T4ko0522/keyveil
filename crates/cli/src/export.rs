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
    let name = path
        .to_str()
        .filter(|s| !s.chars().any(char::is_control))
        .ok_or(io::ErrorKind::InvalidData)?;
    if kind == "git-signing" {
        let quoted = name.replace('\\', "\\\\").replace('"', "\\\"");
        writeln!(out, "[gpg \"openpgp\"]\n\tprogram = \"{quoted}\"")
    } else {
        crate::session::service_path(&path)?;
        let (before, after) = UNIT
            .split_once("\nExecStart=keyveild\n")
            .ok_or(io::ErrorKind::InvalidData)?;
        writeln!(out, "{before}")?;
        if appimage.is_some() {
            // NoNewPrivileges prevents the FUSE helper from mounting the image.
            writeln!(out, "Environment=APPIMAGE_EXTRACT_AND_RUN=1")?;
        }
        write!(out, "ExecStart=\"{name}\"\n{after}")
    }
}
