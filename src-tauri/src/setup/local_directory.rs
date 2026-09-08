use super::{config_error, Diagnostic};
use std::{
    fs,
    os::windows::fs::MetadataExt,
    path::{Component, Path, PathBuf, Prefix},
};
use windows_sys::Win32::{
    Storage::FileSystem::{GetDriveTypeW, FILE_ATTRIBUTE_REPARSE_POINT},
    System::WindowsProgramming::{
        DRIVE_CDROM, DRIVE_FIXED, DRIVE_NO_ROOT_DIR, DRIVE_RAMDISK, DRIVE_REMOVABLE, DRIVE_UNKNOWN,
    },
};

fn check_drive(path: &Path, drive_type: &impl Fn(u8) -> u32) -> Result<(), Diagnostic> {
    let drive = match path.components().next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::Disk(drive) | Prefix::VerbatimDisk(drive) => drive,
            _ => return Err(config_error("invalid", "Use local drive directories, not UNC shares or device paths, including link targets.")),
        },
        _ => return Err(config_error("invalid", "Choose an absolute local drive directory.")),
    };
    let kind = drive_type(drive);
    if matches!(
        kind,
        DRIVE_FIXED | DRIVE_REMOVABLE | DRIVE_CDROM | DRIVE_RAMDISK
    ) {
        return Ok(());
    }
    if matches!(kind, DRIVE_NO_ROOT_DIR | DRIVE_UNKNOWN) {
        return Err(config_error("unavailable", "A configured directory is on a disconnected or unavailable drive. Reconnect the local drive and save again."));
    }
    Err(config_error("invalid", "A directory uses a remote or unsupported drive. Use a connected local drive, not a mapped network drive."))
}

pub(super) fn resolve(path: &Path) -> Result<PathBuf, Diagnostic> {
    resolve_with(
        path,
        &|drive| {
            let root = [drive as u16, b':' as u16, b'\\' as u16, 0];
            // SAFETY: root is a null-terminated UTF-16 drive root, alive for the call.
            unsafe { GetDriveTypeW(root.as_ptr()) }
        },
        0,
    )
}

fn resolve_with(
    path: &Path,
    drive_type: &impl Fn(u8) -> u32,
    links: usize,
) -> Result<PathBuf, Diagnostic> {
    check_drive(path, drive_type)?;
    if !path.is_absolute() || links > 32 {
        return Err(config_error(
            "invalid",
            "Choose an absolute local directory without cyclic or excessively nested links.",
        ));
    }
    let mut resolved = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(_) | Component::RootDir => {
                resolved.push(component);
                continue;
            }
            Component::CurDir => continue,
            Component::ParentDir => {
                return Err(config_error(
                    "invalid",
                    "Use a directory path without parent traversal (..), including link targets.",
                ))
            }
            Component::Normal(_) => resolved.push(component),
        }
        // Inspect one component at a time without following its reparse target.
        // A remote target is rejected before metadata is requested from that target.
        let metadata = fs::symlink_metadata(&resolved).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => config_error("missing", "A configured directory is missing. Restore it or choose an existing directory and save again."),
            _ => config_error("unavailable", "A configured directory cannot be accessed. Check folder permissions and drive availability."),
        })?;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            let target = fs::read_link(&resolved).map_err(|_| config_error("invalid", "A directory has an unsupported reparse point. Use ordinary local directories or local directory links."))?;
            let target = if target.is_absolute() {
                target
            } else {
                resolved.parent().unwrap().join(target)
            };
            resolved = resolve_with(&target, drive_type, links + 1)?;
        } else if !metadata.is_dir() {
            return Err(config_error(
                "invalid",
                "A configured path is a file, not a directory. Choose existing directories.",
            ));
        }
    }
    let canonical = resolved.canonicalize().map_err(|_| config_error("unavailable", "Cannot resolve a configured directory. Check folder access and reconnect any local drive."))?;
    check_drive(&canonical, drive_type)?;
    Ok(canonical)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::WindowsProgramming::DRIVE_REMOTE;

    #[test]
    fn rejects_remote_unknown_drives_and_unc_without_metadata() {
        for kind in [DRIVE_REMOTE, 99] {
            assert_eq!(
                resolve_with(Path::new(r"Z:\not-accessed"), &|_| kind, 0)
                    .unwrap_err()
                    .status,
                "invalid"
            );
        }
        for kind in [DRIVE_NO_ROOT_DIR, DRIVE_UNKNOWN] {
            assert_eq!(
                resolve_with(Path::new(r"Z:\not-accessed"), &|_| kind, 0)
                    .unwrap_err()
                    .status,
                "unavailable"
            );
        }
        for path in [
            r"\\not-accessed\share",
            r"\\?\UNC\not-accessed\share",
            r"\\.\device",
        ] {
            assert_eq!(
                resolve_with(
                    Path::new(path),
                    &|_| panic!("UNC must not query drive type"),
                    0
                )
                .unwrap_err()
                .status,
                "invalid"
            );
        }
        for kind in [DRIVE_FIXED, DRIVE_REMOVABLE, DRIVE_CDROM, DRIVE_RAMDISK] {
            assert!(check_drive(Path::new(r"C:\local"), &|_| kind).is_ok());
        }
    }

    #[test]
    fn local_junction_is_resolved_and_its_target_drive_and_persistence_boundary_checked() {
        let temp = tempfile::tempdir().unwrap();
        let target = temp.path().join("webview");
        let link = temp.path().join("alias");
        fs::create_dir(&target).unwrap();
        // Junctions need no developer mode/admin privilege. Paths are environment values,
        // never interpolated into shell syntax; the fixture touches only this temp folder.
        let status = std::process::Command::new("pwsh")
            .args(["-NoProfile", "-NonInteractive", "-Command", "$ErrorActionPreference = 'Stop'; New-Item -ItemType Junction -Path $env:JOBFINDER_TEST_LINK -Target $env:JOBFINDER_TEST_TARGET | Out-Null"])
            .env("JOBFINDER_TEST_LINK", &link)
            .env("JOBFINDER_TEST_TARGET", &target)
            .status().unwrap();
        assert!(
            status.success(),
            "Creating disposable local junction failed"
        );
        assert_eq!(resolve(&link).unwrap(), target.canonicalize().unwrap());
        let calls = std::cell::Cell::new(0);
        let error = resolve_with(
            &link,
            &|_| {
                calls.set(calls.get() + 1);
                if calls.get() == 1 {
                    DRIVE_FIXED
                } else {
                    DRIVE_REMOTE
                }
            },
            0,
        )
        .unwrap_err();
        assert_eq!(error.status, "invalid");
        assert_eq!(
            calls.get(),
            2,
            "Reparse target drive is checked before following it"
        );
        let mut config = super::super::tests::fixture(temp.path());
        let store = super::super::Store::new(temp.path().join("config"), target);
        config.repository = link.to_string_lossy().into_owned();
        assert_eq!(store.save(&config).status, "invalid");
        assert!(!temp.path().join("config").exists());
    }
}
