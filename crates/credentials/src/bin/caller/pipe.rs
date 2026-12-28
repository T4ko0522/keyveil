use std::{
    fs::{self, Metadata},
    io,
    os::unix::fs::MetadataExt,
    path::Path,
};

pub(super) fn same_file(a: &Metadata, b: &Metadata) -> bool {
    a.dev() == b.dev() && a.ino() == b.ino()
}

pub(super) fn has_pipe(parent: &Path, expected: &Metadata, access: i32) -> io::Result<bool> {
    for fd in fs::read_dir(parent.join("fd"))? {
        let fd = fd?;
        let Ok(metadata) = fs::metadata(fd.path()) else {
            continue;
        };
        if !same_file(expected, &metadata) {
            continue;
        }
        let Ok(info) = fs::read_to_string(parent.join("fdinfo").join(fd.file_name())) else {
            continue;
        };
        let flags = info
            .lines()
            .find_map(|line| line.strip_prefix("flags:"))
            .and_then(|flags| i32::from_str_radix(flags.trim(), 8).ok());
        if flags.is_some_and(|flags| flags & libc::O_ACCMODE == access) {
            return Ok(true);
        }
    }
    Ok(false)
}
