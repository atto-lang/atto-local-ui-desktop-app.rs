//! Opt-in Unix generation discovery. No stale socket unlink or overwrite.
use std::{fs::{self, File, OpenOptions}, io::{self, Read, Write}, os::unix::fs::{MetadataExt, OpenOptionsExt}, path::{Path, PathBuf}};
use crate::endpoint;
const CURRENT: &str = "current";

fn invalid(message: &'static str) -> io::Error { io::Error::new(io::ErrorKind::InvalidInput, message) }
fn denied(message: &'static str) -> io::Error { io::Error::new(io::ErrorKind::PermissionDenied, message) }

fn private_directory(path: &Path) -> io::Result<PathBuf> {
    if !path.is_absolute() || !fs::symlink_metadata(path)?.is_dir() {
        return Err(invalid("runtime directory must be an existing absolute directory, not a symlink"));
    }
    let canonical = path.canonicalize()?;
    endpoint::validate_parent(canonical.join(CURRENT).to_str().ok_or_else(|| invalid("runtime path must be UTF-8"))?)?;
    Ok(canonical)
}

fn private_record(m: &fs::Metadata) -> bool {
    // SAFETY: process effective UID query.
    m.is_file() && m.uid() == unsafe { libc::geteuid() } && m.nlink() == 1 && m.mode() & 0o077 == 0
}

fn socket_path(root: &Path, generation: uuid::Uuid) -> io::Result<String> {
    let path = root.join(format!("d-{}.sock", generation.simple()));
    let name = path.to_str().ok_or_else(|| invalid("runtime path must be UTF-8"))?;
    endpoint::validate_parent(name)?;
    Ok(name.to_owned())
}

pub struct Generation {
    root: PathBuf,
    id: uuid::Uuid,
    socket: String,
    // A separate cooperating profile lock, not the database writer lease.
    _lease: File,
}

impl Generation {
    pub fn acquire(root: &Path) -> io::Result<Self> {
        let root = private_directory(root)?;
        let (_, lease) = endpoint::acquire_database_lease(&root.join("discovery-profile"))?;
        let id = uuid::Uuid::new_v4();
        let socket = socket_path(&root, id)?;
        // Even an astronomically unlikely UUID collision must fail closed.
        match fs::symlink_metadata(&socket) {
            Ok(_) => return Err(io::Error::new(io::ErrorKind::AlreadyExists, "generation socket already exists")),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {},
            Err(e) => return Err(e),
        }
        Ok(Self { root, id, socket, _lease: lease })
    }
    pub fn socket(&self) -> &str { &self.socket }

    /// Call only after binding the listener and initializing the database.
    pub fn publish(&self) -> io::Result<()> {
        use std::os::unix::fs::FileTypeExt;
        let m = fs::symlink_metadata(&self.socket)?;
        if !m.file_type().is_socket() || m.uid() != unsafe { libc::geteuid() } {
            return Err(denied("generation listener is missing or not owned by the user"));
        }
        let path = self.root.join(CURRENT);
        match fs::symlink_metadata(&path) {
            Ok(m) if !private_record(&m) => return Err(denied("unsafe discovery record")),
            Ok(_) => {},
            Err(e) if e.kind() == io::ErrorKind::NotFound => {},
            Err(e) => return Err(e),
        }
        let mut temp = tempfile::NamedTempFile::new_in(&self.root)?;
        writeln!(temp, "{}", self.id.simple())?;
        temp.as_file().sync_all()?;
        temp.persist(&path).map_err(|e| e.error)?;
        File::open(&self.root)?.sync_all()?;
        Ok(())
    }
}

/// Read a bounded record. Never accept a supplied path, only a canonical UUID.
pub fn resolve(root: &Path) -> io::Result<String> {
    let root = private_directory(root)?;
    let file = OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(root.join(CURRENT))?;
    if !private_record(&file.metadata()?) { return Err(denied("unsafe discovery record")); }
    let mut bytes = Vec::new();
    file.take(34).read_to_end(&mut bytes)?;
    if bytes.len() != 33 || bytes[32] != b'\n' { return Err(invalid("invalid discovery record")); }
    let text = std::str::from_utf8(&bytes[..32]).map_err(|_| invalid("invalid generation UUID"))?;
    let id = uuid::Uuid::parse_str(text).map_err(|_| invalid("invalid generation UUID"))?;
    if id.is_nil() || id.simple().to_string() != text { return Err(invalid("noncanonical generation UUID")); }
    socket_path(&root, id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{fs::{PermissionsExt, symlink}, net::UnixListener};
    #[test]
    fn publication_is_exclusive_and_replacement_preserves_old_socket() {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let first = Generation::acquire(dir.path()).unwrap();
        assert!(resolve(dir.path()).is_err());
        assert!(first.publish().is_err());
        let old = first.socket().to_owned();
        let listener = UnixListener::bind(&old).unwrap();
        first.publish().unwrap();
        assert_eq!(resolve(dir.path()).unwrap(), old);
        assert!(Generation::acquire(dir.path()).is_err());
        drop(listener);
        drop(first);
        let next = Generation::acquire(dir.path()).unwrap();
        assert_ne!(next.socket(), old);
        let _listener = UnixListener::bind(next.socket()).unwrap();
        assert_eq!(resolve(dir.path()).unwrap(), old);
        next.publish().unwrap();
        assert_eq!(resolve(dir.path()).unwrap(), next.socket());
        assert!(Path::new(&old).exists());
    }
    #[test]
    fn malformed_and_symlink_records_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join(CURRENT);
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).unwrap();
        file.write_all(b"../../outside.sock\n").unwrap();
        assert!(resolve(dir.path()).is_err());
        drop(file);
        fs::remove_file(&path).unwrap();
        symlink("nonexistent", &path).unwrap();
        assert!(resolve(dir.path()).is_err());
        let generation = Generation::acquire(dir.path()).unwrap();
        let _listener = UnixListener::bind(generation.socket()).unwrap();
        assert!(generation.publish().is_err());
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_symlink());
    }
}
