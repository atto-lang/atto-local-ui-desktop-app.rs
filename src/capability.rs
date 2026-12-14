//! Subscriber capability loading; never report the capability in diagnostics.
use std::{ffi::OsString, io};
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn parse(bytes: &[u8]) -> io::Result<String> {
    if bytes.len() != 32 || !bytes.iter().all(u8::is_ascii_hexdigit) {
        return Err(invalid("subscriber capability must contain 32 hexadecimal characters"));
    }
    String::from_utf8(bytes.to_vec()).map_err(|_| invalid("invalid subscriber capability"))
}
pub fn subscriber(file: Option<OsString>) -> io::Result<String> {
    choose(file, std::env::var_os("ATTO_LOCALD_TOKEN"))
}
fn choose(file: Option<OsString>, env: Option<OsString>) -> io::Result<String> {
    match (file, env) {
        (Some(_), Some(_)) => Err(invalid("token-file and ATTO_LOCALD_TOKEN are exclusive")),
        (None, Some(s)) => parse(s.to_str().ok_or_else(|| invalid("invalid capability encoding"))?.as_bytes()),
        (None, None) => Err(invalid("missing subscriber capability")),
        (Some(path), None) => {
            #[cfg(unix)]
            { read_file(std::path::Path::new(&path)) }
            #[cfg(not(unix))]
            { let _ = path; Err(invalid("token-file is Unix only")) }
        }
    }
}
#[cfg(unix)]
fn read_file(path: &std::path::Path) -> io::Result<String> {
    use std::{fs::OpenOptions, io::Read, os::unix::fs::{MetadataExt, OpenOptionsExt}};
    let name = path.to_str().ok_or_else(|| invalid("capability path must be UTF-8"))?;
    crate::endpoint::validate_parent(name)?;
    let file = OpenOptions::new().read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK).open(path)?;
    let m = file.metadata()?;
    if !m.is_file() || m.uid() != unsafe { libc::geteuid() } || m.nlink() != 1 || m.mode() & 0o077 != 0 {
        return Err(io::Error::new(io::ErrorKind::PermissionDenied, "capability file must be private, owned, regular and single-link"));
    }
    // One optional LF is convenient for openssl-generated files. No trimming,
    // CR, spaces, extra lines or unbounded reads.
    let mut bytes = Vec::new();
    file.take(34).read_to_end(&mut bytes)?;
    if bytes.len() == 33 && bytes[32] == b'\n' { bytes.pop(); }
    parse(&bytes)
}
#[cfg(test)]
mod tests {
    use super::*;
    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    #[test]
    fn exclusive_source_and_exact_legacy_encoding() {
        assert_eq!(choose(None,Some(TOKEN.into())).unwrap(), TOKEN);
        assert!(choose(None,None).is_err());
        assert!(choose(Some("file".into()),Some(TOKEN.into())).is_err());
        assert!(choose(None,Some(format!("{TOKEN}\n").into())).is_err());
        assert!(choose(None,Some("not-a-token".into())).is_err());
    }
    #[cfg(unix)]
    #[test]
    fn file_mode_owner_type_link_and_length_guard() {
        use std::{fs::{self, OpenOptions},io::Write,os::unix::fs::{OpenOptionsExt,PermissionsExt,symlink}};
        let dir=tempfile::tempdir().unwrap();
        fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o700)).unwrap();
        let path=dir.path().join("token");
        writeln!(OpenOptions::new().write(true).create_new(true).mode(0o600).open(&path).unwrap(),"{TOKEN}").unwrap();
        assert_eq!(read_file(&path).unwrap(),TOKEN);
        fs::set_permissions(&path,fs::Permissions::from_mode(0o644)).unwrap();
        assert!(read_file(&path).is_err());
        fs::set_permissions(&path,fs::Permissions::from_mode(0o600)).unwrap();
        let link=dir.path().join("link");
        fs::hard_link(&path,&link).unwrap();
        assert!(read_file(&path).is_err());
        fs::remove_file(&link).unwrap();
        symlink(&path,&link).unwrap();
        assert!(read_file(&link).is_err());
        assert!(read_file(dir.path()).is_err());
        fs::write(&path,format!("{TOKEN}\nextra")).unwrap();
        assert!(read_file(&path).is_err());
        fs::write(&path,TOKEN).unwrap();
        assert_eq!(read_file(&path).unwrap(),TOKEN);
        fs::set_permissions(dir.path(),fs::Permissions::from_mode(0o755)).unwrap();
        assert!(read_file(&path).is_err());
    }
}
