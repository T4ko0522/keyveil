//! Editors do not take Keyveil's directory lock. Keep the file actually
//! displaced by each rename until both the registration and its marker match.
use super::{INVALID, MAX};
use rustix::fs::{CWD, RenameFlags, renameat_with};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};
use zeroize::Zeroizing;

pub(super) fn load(path: &Path) -> io::Result<Option<Zeroizing<Vec<u8>>>> {
    let file = match OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let m = file.metadata()?;
    if !m.is_file()
        || m.nlink() != 1
        || m.uid() != rustix::process::geteuid().as_raw()
        || m.mode() & 0o022 != 0
        || m.len() > MAX as u64
    {
        return Err(INVALID.into());
    }
    let mut bytes = Zeroizing::new(Vec::with_capacity(m.len() as usize));
    file.take(MAX as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > MAX {
        return Err(INVALID.into());
    }
    Ok(Some(bytes))
}

fn matches(path: &Path, expected: Option<&[u8]>) -> bool {
    matches!(load(path), Ok(bytes) if bytes.as_ref().map(|b| b.as_slice()) == expected)
}

// A rename preserves the inode and mtime. Never infer ownership from a
// leftover backup: the user can recreate an identical hook after removal.
#[derive(Serialize, Deserialize, PartialEq, Eq)]
struct Revision {
    dev: u64,
    ino: u64,
    mtime: i64,
    nsec: i64,
}

impl Revision {
    fn read(path: &Path) -> io::Result<Self> {
        let meta = fs::symlink_metadata(path)?;
        Ok(Self {
            dev: meta.dev(),
            ino: meta.ino(),
            mtime: meta.mtime(),
            nsec: meta.mtime_nsec(),
        })
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    before: Option<Revision>,
    previous: Option<String>,
    after: Option<Revision>,
    next: Option<String>,
}

pub(super) struct Owner {
    pub(super) executable: Option<String>,
    pub(super) pending: bool,
}

impl Owner {
    pub(super) fn read(marker: Option<&[u8]>, path: &Path, exists: bool) -> io::Result<Self> {
        let Some(bytes) = marker else {
            return Ok(Self {
                executable: None,
                pending: false,
            });
        };
        let exe = std::str::from_utf8(bytes).map_err(|_| INVALID)?;
        if super::render::validate(exe).is_ok() {
            return Ok(Self {
                executable: Some(exe.into()),
                pending: false,
            });
        }
        let pending: Pending = serde_json::from_slice(bytes)?;
        if (pending.previous.is_none() && pending.next.is_none())
            || (pending.previous.is_some() && pending.before.is_none())
            || (pending.next.is_some() && pending.after.is_none())
            || pending.before == pending.after
        {
            return Err(INVALID.into());
        }
        for owner in pending.previous.iter().chain(&pending.next) {
            super::render::validate(owner)?;
        }
        let actual = exists.then(|| Revision::read(path)).transpose()?;
        let executable = if actual == pending.before {
            pending.previous
        } else if actual == pending.after {
            pending.next
        } else {
            // A subsequent user save invalidates ownership. The planner may
            // clean up the marker only if there is no longer a matching hook.
            None
        };
        Ok(Self {
            executable,
            pending: true,
        })
    }
}

/// Move a file without clobbering a concurrent creation. When both names
/// exist, exchange them atomically so readers never see a missing settings file.
fn swap(from: &Path, to: &Path, source: bool, target: bool) -> io::Result<()> {
    let (from, to, flags) = match (source, target) {
        (true, true) => (from, to, RenameFlags::EXCHANGE),
        (true, false) => (from, to, RenameFlags::NOREPLACE),
        (false, true) => (to, from, RenameFlags::NOREPLACE),
        (false, false) => return Ok(()),
    };
    Ok(renameat_with(CWD, from, CWD, to, flags)?)
}

pub(super) struct Edit<'a> {
    path: &'a Path,
    temp: PathBuf,
    before: Option<&'a [u8]>,
    after: Option<&'a [u8]>,
}

impl<'a> Edit<'a> {
    pub(super) fn new(
        path: &'a Path,
        before: Option<&'a [u8]>,
        after: Option<&'a [u8]>,
    ) -> io::Result<Self> {
        let name = path.file_name().ok_or(INVALID)?.to_string_lossy();
        // A new process (especially inside a PID namespace) may reuse the
        // interrupted writer's PID. Never reuse its staging or recovery file.
        let base = format!(".keyveil-{name}-{}", std::process::id());
        let mut temp = path.with_file_name(&base);
        let mut attempt = 0_u64;
        while fs::symlink_metadata(&temp).is_ok() {
            attempt += 1;
            temp = path.with_file_name(format!("{base}-{attempt}"));
        }
        Ok(Self {
            path,
            temp,
            before,
            after,
        })
    }

    fn stage(&self) -> io::Result<()> {
        if let Some(bytes) = self.after {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&self.temp)?;
            if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
                let _ = fs::remove_file(&self.temp);
                return Err(error);
            }
        }
        Ok(())
    }

    fn discard_staged(&self) {
        if self.after.is_some()
            && (!matches(&self.temp, self.after) || fs::remove_file(&self.temp).is_err())
        {
            self.warn();
        }
    }

    fn intact(&self) -> bool {
        matches(self.path, self.after)
            && (self.before.is_none() || matches(&self.temp, self.before))
    }

    fn remove_backup(&self) -> io::Result<()> {
        if self.before.is_some() {
            fs::remove_file(&self.temp).inspect_err(|_| self.warn())?;
        }
        Ok(())
    }

    // An editor can save through its original descriptor even several
    // transactions later. A copy or automatic rotation would lose that save.
    fn retain_previous(&self) -> io::Result<()> {
        use rustix::fs::{Mode, OFlags, openat};
        use std::os::unix::fs::DirBuilderExt;

        let dir = self.path.with_file_name(".keyveil-backups");
        if let Err(err) = fs::DirBuilder::new().mode(0o700).create(&dir)
            && err.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(err);
        }
        let directory = fs::File::from(openat(
            CWD,
            &dir,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )?);
        let meta = directory.metadata()?;
        if meta.uid() != rustix::process::geteuid().as_raw() || meta.mode() & 0o077 != 0 {
            return Err(INVALID.into());
        }
        let file = self
            .path
            .file_name()
            .ok_or(INVALID)?
            .to_str()
            .ok_or(INVALID)?;
        let original = fs::symlink_metadata(&self.temp)?;
        let name = format!("{file}.{}.bak", original.ino());
        renameat_with(
            CWD,
            &self.temp,
            &directory,
            name.as_str(),
            RenameFlags::NOREPLACE,
        )?;
        let _ = writeln!(
            io::stderr().lock(),
            "置換前のファイルを退避しました。編集終了後に内容を確認してください。{}",
            dir.join(name).display()
        );
        Ok(())
    }

    fn warn(&self) {
        eprintln!(
            "設定の競合または書き込みエラーにより退避ファイルを残しました。{}",
            self.temp.display()
        );
    }

    fn rollback(&self) {
        // If yet another writer has saved, retain both versions for recovery.
        if matches(self.path, self.after)
            && swap(
                self.path,
                &self.temp,
                self.after.is_some(),
                self.before.is_some(),
            )
            .is_ok()
        {
            self.discard_staged();
        } else if self.before.is_some() {
            self.warn();
        }
    }

    fn publish(&self) -> io::Result<()> {
        // Avoid even a transient replacement when the edit is already visible.
        // The check after the swap also covers a save racing this read.
        if !matches(self.path, self.before) {
            self.discard_staged();
            return Err(INVALID.into());
        }
        if let Err(error) = swap(
            &self.temp,
            self.path,
            self.after.is_some(),
            self.before.is_some(),
        ) {
            self.discard_staged();
            return Err(error);
        }
        if self.before.is_some() && !matches(&self.temp, self.before) {
            self.rollback();
            return Err(INVALID.into());
        }
        Ok(())
    }

    pub(super) fn apply(self) -> io::Result<()> {
        self.stage()?;
        self.publish()?;
        self.remove_backup()
    }
}

pub(super) fn commit(
    marker: Edit<'_>,
    registration: Edit<'_>,
    previous: Option<&str>,
) -> io::Result<()> {
    registration.stage()?;
    // Even the first install needs an unpublished state. A user may create
    // an identical hook while this process is stopped before the rename.
    let pending = pending_marker(previous, marker.after, &registration)
        .inspect_err(|_| registration.discard_staged())?;
    let transition = Edit {
        after: Some(&pending),
        ..marker
    };
    publish_pair(transition, registration)?;
    Edit::new(marker.path, Some(&pending), marker.after)?.apply()
}

fn pending_marker(
    previous: Option<&str>,
    next: Option<&[u8]>,
    registration: &Edit<'_>,
) -> io::Result<Vec<u8>> {
    let transaction = Pending {
        previous: previous.map(str::to_owned),
        before: registration
            .before
            .map(|_| Revision::read(registration.path))
            .transpose()?,
        after: registration
            .after
            .map(|_| Revision::read(&registration.temp))
            .transpose()?,
        next: next
            .map(|s| {
                std::str::from_utf8(s)
                    .map(str::to_owned)
                    .map_err(|_| INVALID)
            })
            .transpose()?,
    };
    Ok(serde_json::to_vec(&transaction)?)
}

fn publish_pair(marker: Edit<'_>, registration: Edit<'_>) -> io::Result<()> {
    if let Err(error) = marker.stage().and_then(|_| marker.publish()) {
        registration.discard_staged();
        return Err(error);
    }
    if let Err(error) = registration.publish() {
        marker.rollback();
        return Err(error);
    }
    finish(marker, registration)
}

fn finish(marker: Edit<'_>, registration: Edit<'_>) -> io::Result<()> {
    // A writer with an already open file may have saved to the old inode.
    // Check both versions while we can still restore the pair.
    if !marker.intact() || !registration.intact() {
        registration.rollback();
        marker.rollback();
        return Err(INVALID.into());
    }
    if registration.before.is_some() && registration.retain_previous().is_err() {
        registration.warn();
    }
    marker.remove_backup()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::setup::{Action, Harness, State, manage_for};

    #[test]
    fn a_path_without_a_file_name_is_rejected_before_staging() {
        assert!(matches!(
            Edit::new(Path::new("/"), None, Some(b"settings")),
            Err(err) if err.kind() == INVALID
        ));
    }

    #[test]
    fn a_retry_finishes_the_marker_only_for_the_registration_that_was_published() {
        for harness in [
            Harness::Claude,
            Harness::Codex,
            Harness::OpenCode,
            Harness::Pi,
        ] {
            for (old, new) in [
                ("/old/keyveil", "/new/keyveil"),
                (
                    r#"{"appimage":"/old/keyveil"}"#,
                    r#"{"appimage":"/new/keyveil"}"#,
                ),
            ] {
                for remove in [false, true] {
                    let home = tempfile::tempdir().unwrap();
                    let dir = home.path().join(harness.name());
                    manage_for(&dir, old, Action::Install, true, harness).unwrap();
                    let target = match harness {
                        Harness::OpenCode => dir.join("plugins"),
                        Harness::Pi => dir.join("extensions"),
                        _ => dir.clone(),
                    };
                    let path = target.join(harness.filename());
                    let marker = target.join(".keyveil-pre-tool-use");
                    let prior = fs::read_to_string(&path).unwrap();
                    let updated = prior.replace("/old/keyveil", "/new/keyveil");
                    let after = if !remove {
                        Some(updated.as_bytes())
                    } else if matches!(harness, Harness::Claude | Harness::Codex) {
                        Some(b"{}\n".as_slice())
                    } else {
                        None
                    };
                    let registration = Edit::new(&path, Some(prior.as_bytes()), after).unwrap();
                    registration.stage().unwrap();
                    let next = (!remove).then_some(new.as_bytes());
                    let pending = pending_marker(Some(old), next, &registration).unwrap();
                    let record = Edit::new(&marker, Some(old.as_bytes()), Some(&pending)).unwrap();
                    publish_pair(record, registration).unwrap();

                    // The process died after the switch, before clearing the pending record.
                    let retry = if remove {
                        Action::Uninstall
                    } else {
                        Action::Install
                    };
                    let change = |apply| manage_for(&dir, new, retry, apply, harness);
                    let expected = if remove {
                        State::Orphan
                    } else {
                        State::Recover
                    };
                    assert_eq!(change(false).unwrap(), expected);
                    assert_eq!(fs::read(&marker).unwrap(), pending);
                    assert_eq!(change(true).unwrap(), expected);
                    assert!(matches(&marker, next));
                    assert!(matches(&path, after));

                    // The same pending record must not authorize another inode.
                    fs::write(&marker, &pending).unwrap();
                    let user = target.join("user-copy");
                    fs::write(&user, &prior).unwrap();
                    fs::rename(user, &path).unwrap();
                    assert!(manage_for(&dir, new, Action::Uninstall, true, harness).is_err());
                    assert_eq!(fs::read_to_string(&path).unwrap(), prior);
                }
            }
        }
    }

    #[test]
    fn late_save_to_the_displaced_settings_remains_recoverable_across_updates() {
        for harness in [Harness::Claude, Harness::Codex] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join(harness.filename());
            fs::write(&path, br#"{"model":"first"}"#).unwrap();
            let mut editor = OpenOptions::new().write(true).open(&path).unwrap();
            let install =
                |exe| manage_for(root.path(), exe, Action::Install, true, harness).unwrap();
            install("/one");
            install("/two");
            install("/three");
            editor.set_len(0).unwrap();
            editor.write_all(br#"{"model":"late-save"}"#).unwrap();
            drop(editor);
            let backups = root.path().join(".keyveil-backups");
            assert_eq!(fs::metadata(&backups).unwrap().mode() & 0o777, 0o700);
            let saved = || {
                fs::read_dir(&backups).unwrap().flatten().any(|entry| {
                    fs::read(entry.path()).is_ok_and(|data| data == br#"{"model":"late-save"}"#)
                })
            };
            assert!(saved(), "lost a save through the original file descriptor");
            install("/four");
            assert!(saved());
            assert_eq!(fs::read_dir(&backups).unwrap().count(), 4);
        }
    }

    #[test]
    fn removing_a_hook_after_interruption_allows_cleaning_only_its_marker() {
        for harness in [
            Harness::Claude,
            Harness::Codex,
            Harness::OpenCode,
            Harness::Pi,
        ] {
            let root = tempfile::tempdir().unwrap();
            let dir = root.path().join(harness.name());
            let change = |action, apply| manage_for(&dir, "/bin/keyveil", action, apply, harness);
            change(Action::Install, true).unwrap();
            let target = match harness {
                Harness::OpenCode => dir.join("plugins"),
                Harness::Pi => dir.join("extensions"),
                _ => dir.clone(),
            };
            let path = target.join(harness.filename());
            let marker = target.join(".keyveil-pre-tool-use");
            let original = fs::read(&path).unwrap();
            let edit = Edit::new(&path, Some(&original), Some(b"staged")).unwrap();
            edit.stage().unwrap();
            let pending =
                pending_marker(Some("/bin/keyveil"), Some(b"/next/keyveil"), &edit).unwrap();
            fs::write(&marker, &pending).unwrap();
            let user = br#"{"model":"user"}"#;
            if matches!(harness, Harness::Claude | Harness::Codex) {
                fs::write(&path, user).unwrap();
            } else {
                fs::remove_file(&path).unwrap();
            }
            assert_eq!(change(Action::Uninstall, false).unwrap(), State::Orphan);
            assert_eq!(fs::read(&marker).unwrap(), pending);
            assert_eq!(change(Action::Uninstall, true).unwrap(), State::Orphan);
            assert!(!marker.exists());
            if matches!(harness, Harness::Claude | Harness::Codex) {
                assert_eq!(fs::read(&path).unwrap(), user);
            } else {
                assert!(!path.exists());
            }
        }
    }

    #[test]
    fn backup_directory_symlinks_and_existing_files_are_never_followed_or_replaced() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let edit = Edit::new(&path, Some(b"old"), None).unwrap();
        fs::write(&edit.temp, b"old").unwrap();
        let backups = root.path().join(".keyveil-backups");
        let outside = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(outside.path(), &backups).unwrap();
        assert!(edit.retain_previous().is_err());
        assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 0);
        fs::remove_file(&backups).unwrap();
        fs::create_dir(&backups).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&backups, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(edit.retain_previous().is_err());
        fs::set_permissions(&backups, fs::Permissions::from_mode(0o700)).unwrap();
        let prior = backups.join(format!(
            "settings.json.{}.bak",
            fs::metadata(&edit.temp).unwrap().ino()
        ));
        fs::write(&prior, b"user").unwrap();
        assert!(edit.retain_previous().is_err());
        assert_eq!(fs::read(&prior).unwrap(), b"user");
        assert_eq!(fs::read(&edit.temp).unwrap(), b"old");
    }

    #[test]
    fn a_retry_does_not_reuse_or_remove_staged_files_from_the_same_pid() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("settings.json");
        let marker = root.path().join(".keyveil-pre-tool-use");
        let staged = Edit::new(&path, None, Some(b"interrupted")).unwrap();
        let staged_record = Edit::new(&marker, None, Some(b"interrupted")).unwrap();
        staged.stage().unwrap();
        staged_record.stage().unwrap();
        for action in [Action::Install, Action::Uninstall] {
            manage_for(root.path(), "/bin/keyveil", action, true, Harness::Claude).unwrap();
            assert_eq!(fs::read(&staged.temp).unwrap(), b"interrupted");
            assert_eq!(fs::read(&staged_record.temp).unwrap(), b"interrupted");
        }
    }

    #[test]
    fn an_interrupted_first_install_never_claims_a_separately_created_copy() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        let marker = dir.path().join(".keyveil-pre-tool-use");
        let expected = b"/example/keyveil";
        let settings = br#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"/example/keyveil pre-tool-use claude"}]}]}}"#;
        let registration = Edit::new(&file, None, Some(settings)).unwrap();
        registration.stage().unwrap();
        let pending = pending_marker(None, Some(expected), &registration).unwrap();
        let record = Edit::new(&marker, None, Some(&pending)).unwrap();
        record.stage().unwrap();
        record.publish().unwrap();
        fs::rename(&registration.temp, dir.path().join("unpublished")).unwrap();
        fs::write(&file, settings).unwrap();
        assert!(
            manage_for(
                dir.path(),
                "/example/keyveil",
                Action::Uninstall,
                true,
                Harness::Claude
            )
            .is_err()
        );
        assert_eq!(fs::read(&file).unwrap(), settings);
    }

    #[test]
    fn a_save_through_an_open_file_before_completion_rolls_back_both_files() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let marker = dir.path().join(".keyveil-pre-tool-use");
        fs::write(&path, b"old").unwrap();
        let mut editor = OpenOptions::new().write(true).open(&path).unwrap();
        let record = Edit::new(&marker, None, Some(b"keyveil")).unwrap();
        let registration = Edit::new(&path, Some(b"old"), Some(b"with-hook")).unwrap();
        for edit in [&record, &registration] {
            edit.stage().unwrap();
            edit.publish().unwrap();
        }
        editor.write_all(b"concurrent").unwrap();
        assert!(finish(record, registration).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"concurrent");
        assert!(!marker.exists());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn concurrent_creation_or_change_is_never_discarded() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let marker = dir.path().join(".keyveil-pre-tool-use");
        for before in [None, Some(&b"old"[..])] {
            fs::write(&path, b"concurrent").unwrap();
            fs::write(&marker, b"old-path").unwrap();
            assert!(
                commit(
                    Edit::new(&marker, Some(b"old-path"), Some(b"new-path")).unwrap(),
                    Edit::new(&path, before, Some(b"keyveil")).unwrap(),
                    None,
                )
                .is_err()
            );
            assert_eq!(fs::read(&path).unwrap(), b"concurrent");
            assert_eq!(fs::read(&marker).unwrap(), b"old-path");
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
    }
}
