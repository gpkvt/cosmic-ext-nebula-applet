//! One applet per desktop user, using the existing Rust standard library.
use std::{
    fs::{self, File, OpenOptions, TryLockError},
    io,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

const LOCK_NAME: &str = "cosmic-ext-nebula-applet.lock";

pub(crate) fn acquire() -> io::Result<Option<File>> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "XDG_RUNTIME_DIR is not set"))?;
    acquire_in(Path::new(&runtime))
}

fn acquire_in(runtime: &Path) -> io::Result<Option<File>> {
    if !runtime.is_absolute() {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "XDG_RUNTIME_DIR must be absolute"));
    }
    let metadata = fs::symlink_metadata(runtime)?;
    if !metadata.is_dir() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "XDG_RUNTIME_DIR must be a private directory"));
    }
    let path = runtime.join(LOCK_NAME);
    // Never truncate or unlink the lock file: another process could otherwise
    // lock a different inode. The kernel releases the lock on process exit,
    // including crashes; the empty file is safe to reuse.
    let file = OpenOptions::new().read(true).write(true).create(true)
        .truncate(false).mode(0o600).open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.permissions().mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "Applet lock must be a private regular file"));
    }
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runtime() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        dir
    }

    #[test]
    fn rejects_second_instance_and_allows_restart() {
        let dir = runtime();
        let first = acquire_in(dir.path()).unwrap().unwrap();
        assert!(acquire_in(dir.path()).unwrap().is_none());
        assert_eq!(fs::metadata(dir.path().join(LOCK_NAME)).unwrap().permissions().mode() & 0o777, 0o600);
        drop(first);
        assert!(dir.path().join(LOCK_NAME).is_file());
        let next = acquire_in(dir.path()).unwrap().unwrap();
        assert!(acquire_in(dir.path()).unwrap().is_none());
        drop(next);
    }

    #[test]
    fn independent_user_runtime_directories_do_not_conflict() {
        let first = runtime();
        let second = runtime();
        let _a = acquire_in(first.path()).unwrap().unwrap();
        let _b = acquire_in(second.path()).unwrap().unwrap();
    }

    #[test]
    fn invalid_runtime_directory_fails_closed() {
        let dir = runtime();
        assert!(acquire_in(Path::new("relative")).is_err());
        assert!(acquire_in(&dir.path().join("missing")).is_err());
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o755)).unwrap();
        assert!(acquire_in(dir.path()).is_err());
        assert!(!dir.path().join(LOCK_NAME).exists());
    }
}
