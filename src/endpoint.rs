//! Native endpoints never select TCP or a remote named pipe.
use std::io;
#[cfg(unix)]
use std::path::Path;

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "expected a private local IPC endpoint")
}

pub fn validate_name(name: &str) -> io::Result<()> {
    if name.is_empty() || name.chars().any(char::is_control) { return Err(invalid()); }
    #[cfg(unix)]
    {
        use std::path::Component;
        let p = Path::new(name);
        if !p.is_absolute() || p.file_name().is_none() ||
            p.components().any(|c| matches!(c, Component::ParentDir | Component::CurDir)) {
            return Err(invalid());
        }
    }
    #[cfg(windows)]
    {
        let Some(suffix) = name.strip_prefix(r"\\.\pipe\") else { return Err(invalid()); };
        if suffix.is_empty() || suffix.len() > 200 ||
            !suffix.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b)) {
            return Err(invalid());
        }
    }
    Ok(())
}

pub fn validate_parent(name: &str) -> io::Result<()> {
    validate_name(name)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let parent = Path::new(name).parent().ok_or_else(invalid)?;
        let meta = std::fs::symlink_metadata(parent)?;
        // SAFETY: geteuid is a side-effect-free process identity query.
        let uid = unsafe { libc::geteuid() };
        if !meta.is_dir() || meta.uid() != uid || meta.mode() & 0o077 != 0 {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied,
                "socket directory must be owned by the effective user and private"));
        }
        // Ancestor symlinks and path replacement are not eliminated by this check;
        // operator-controlled runtime directory and peer authentication are required.
    }
    Ok(())
}

/// On Unix the kernel supplies the peer's effective UID, not a claimed PID.
/// Windows SID/ACL qualification remains open; this function is Unix-only.
#[cfg(unix)]
pub fn require_same_user(stream: &interprocess::local_socket::tokio::Stream) -> io::Result<()> {
    use interprocess::local_socket::traits::StreamCommon;
    let peer = stream.peer_creds()?;
    // SAFETY: geteuid reads the caller's effective user identity.
    if peer.euid() != Some(unsafe { libc::geteuid() }) {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "local peer user mismatch"));
    }
    Ok(())
}

/// A cooperating Unix daemon owns a single writer lease per canonical database
/// path. The persistent lock inode is never unlinked, including on shutdown.
#[cfg(unix)]
pub fn acquire_database_lease(db: &Path) -> io::Result<(std::path::PathBuf, std::fs::File)> {
    use std::fs::{self, OpenOptions};
    use std::os::{fd::AsRawFd, unix::fs::{MetadataExt, OpenOptionsExt}};
    let name = db.file_name().ok_or_else(invalid)?;
    if name.to_string_lossy().ends_with(".atto-locald.lock") { return Err(invalid()); }
    let parent = db.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or_else(|| Path::new(".")).canonicalize()?;
    let path = parent.join(name);
    validate_parent(path.to_str().ok_or_else(invalid)?)?;
    let uid = unsafe { libc::geteuid() };
    match fs::symlink_metadata(&path) {
        Ok(m) if !m.is_file() || m.uid() != uid || m.nlink() != 1 =>
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "unsafe telemetry database path")),
        Ok(_) => {},
        Err(e) if e.kind() == io::ErrorKind::NotFound => {},
        Err(e) => return Err(e),
    }
    let mut lock_name = name.to_os_string();
    lock_name.push(".atto-locald.lock");
    let lock_path = parent.join(lock_name);
    let file = OpenOptions::new().read(true).write(true).create(true).mode(0o600)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(&lock_path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.uid() != uid || m.nlink() != 1 || m.mode() & 0o077 != 0 || m.len() != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "unsafe daemon lease file"));
    }
    // SAFETY: the descriptor is owned and remains live throughout this call;
    // the OS releases the lock when the last owning descriptor is closed.
    if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let current = fs::symlink_metadata(&lock_path)?;
    if current.dev() != m.dev() || current.ino() != m.ino() || current.nlink() != 1 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "daemon lease path changed"));
    }
    Ok((path, file))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_network_endpoint_names() {
        for s in ["127.0.0.1:7000", "tcp://localhost:7000", "relative.sock", "", "bad\nname", r"\\remote\pipe\atto"] {
            assert!(validate_name(s).is_err(), "{s}");
        }
        #[cfg(unix)] {
            assert!(validate_name("/tmp/private/atto.sock").is_ok());
            assert!(validate_name("/tmp/../atto.sock").is_err());
        }
        #[cfg(windows)] {
            assert!(validate_name(r"\\.\pipe\atto-test").is_ok());
            assert!(validate_name(r"\\.\pipe\a\b").is_err());
        }
    }
    #[cfg(unix)]
    #[test]
    fn writer_lease_is_exclusive_and_reusable_without_unlink() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let db = dir.path().join("db.sqlite");
        let (_, first) = acquire_database_lease(&db).unwrap();
        assert!(acquire_database_lease(&db).is_err());
        let lock = dir.path().join("db.sqlite.atto-locald.lock");
        drop(first);
        assert!(lock.is_file());
        let (_, second) = acquire_database_lease(&db).unwrap();
        drop(second);
        let alias = dir.path().join("alias.sqlite");
        symlink(&db, &alias).unwrap();
        assert!(acquire_database_lease(&alias).is_err());
        let other = dir.path().join("other.sqlite");
        symlink(&lock, dir.path().join("other.sqlite.atto-locald.lock")).unwrap();
        assert!(acquire_database_lease(&other).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn private_directory_required() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("atto.sock");
        let socket = socket.to_str().unwrap();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(validate_parent(socket).is_ok());
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(validate_parent(socket).is_err());
    }
}
