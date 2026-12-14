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
    m.is_file() && m.uid() == unsafe { libc::geteuid() } && m.mode() & 0o077 == 0
}

fn socket_path(root: &Path, generation: uuid::Uuid) -> io::Result<String> {
    let path = root.join(format!("d-{}.sock", generation.simple()));
    let name = path.to_str().ok_or_else(|| invalid("runtime path must be UTF-8"))?;
    endpoint::validate_parent(name)?;
    // Validate platform sockaddr_un length up front, without creating a socket.
    std::os::unix::net::SocketAddr::from_pathname(&path)?;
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

    /// Database and spool must not collide with the reserved discovery files.
    /// Inputs are already canonicalized by the daemon startup path.
    pub fn validate_storage(&self, db: &Path, spool: &Path) -> io::Result<()> {
        if db.starts_with(&self.root) || spool.starts_with(&self.root) {
            return Err(invalid("database and spool must be outside runtime directory"));
        }
        Ok(())
    }

    /// Call only after binding the listener and initializing the database.
    pub fn publish(&self) -> io::Result<()> {
        use std::os::unix::fs::FileTypeExt;
        let m = fs::symlink_metadata(&self.socket)?;
        if !m.file_type().is_socket() || m.uid() != unsafe { libc::geteuid() } {
            return Err(denied("generation listener is missing or not owned by the user"));
        }
        let path = self.root.join(CURRENT);
        match fs::symlink_metadata(&path) {
            Ok(m) if !private_record(&m) || m.nlink() != 1 => return Err(denied("unsafe discovery record")),
            Ok(_) => { read_generation(open_record(&path)?)?; },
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
    let id = read_generation(open_record(&root.join(CURRENT))?)?;
    socket_path(&root, id)
}

fn open_record(path: &Path) -> io::Result<File> {
    OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK)
        .open(path)
}

fn read_generation(file: File) -> io::Result<uuid::Uuid> {
    let metadata = file.metadata()?;
    // An atomic rename can detach an already-open old record (nlink=0).
    // Its complete immutable bytes are safe to read; reject hard links.
    if !private_record(&metadata) || metadata.nlink() > 1 { return Err(denied("unsafe discovery record")); }
    let mut bytes = Vec::new();
    file.take(34).read_to_end(&mut bytes)?;
    if bytes.len() != 33 || bytes[32] != b'\n' { return Err(invalid("invalid discovery record")); }
    let text = std::str::from_utf8(&bytes[..32]).map_err(|_| invalid("invalid generation UUID"))?;
    let id = uuid::Uuid::parse_str(text).map_err(|_| invalid("invalid generation UUID"))?;
    if id.is_nil() || id.simple().to_string() != text { return Err(invalid("noncanonical generation UUID")); }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::{fs::{PermissionsExt, symlink}, net::UnixListener};
    #[test]
    fn publication_is_exclusive_and_replacement_preserves_old_socket() {
        let dir = tempfile::Builder::new().prefix("ag-").tempdir_in("/tmp").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let first = Generation::acquire(dir.path()).unwrap();
        assert!(resolve(dir.path()).is_err());
        assert!(first.publish().is_err());
        let old = first.socket().to_owned();
        let first_id = first.id;
        let canonical = dir.path().canonicalize().unwrap();
        assert!(first.validate_storage(&canonical.join("current"), Path::new("/outside")).is_err());
        assert!(first.validate_storage(Path::new("/outside/db"), &canonical).is_err());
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
        let previous = open_record(&dir.path().join(CURRENT)).unwrap();
        next.publish().unwrap();
        assert_eq!(read_generation(previous).unwrap(), first_id);
        assert_eq!(resolve(dir.path()).unwrap(), next.socket());
        assert!(Path::new(&old).exists());
    }
    #[test]
    fn malformed_and_symlink_records_are_refused() {
        let dir = tempfile::Builder::new().prefix("ag-").tempdir_in("/tmp").unwrap();
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        let path = dir.path().join(CURRENT);
        let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).unwrap();
        file.write_all(b"../../outside.sock\n").unwrap();
        assert!(resolve(dir.path()).is_err());
        drop(file);
        let generation = Generation::acquire(dir.path()).unwrap();
        let _listener = UnixListener::bind(generation.socket()).unwrap();
        assert!(generation.publish().is_err());
        assert_eq!(fs::read(&path).unwrap(), b"../../outside.sock\n");
        fs::remove_file(&path).unwrap();
        symlink("nonexistent", &path).unwrap();
        assert!(resolve(dir.path()).is_err());
        assert!(generation.publish().is_err());
        assert!(fs::symlink_metadata(&path).unwrap().file_type().is_symlink());
    }
}
