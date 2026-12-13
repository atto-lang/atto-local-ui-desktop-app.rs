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
