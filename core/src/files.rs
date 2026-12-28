//! Writing a file without ever leaving half of it.

use std::io::Write;
use std::path::Path;

/// Write next to the file and swap, so that a crash never leaves half a file. A file that
/// holds a password is readable by its owner only.
pub fn replace(path: &Path, text: &str, secret: bool) -> std::io::Result<()> {
    let path = path.canonicalize()?;
    // hidden, and not `.md`: nothing that watches the folder takes it for a note
    let tmp = path.with_file_name(format!(".{}.atlas-new", path.file_name().unwrap_or_default().to_string_lossy()));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    let mut perm = path.metadata()?.permissions();
    #[cfg(unix)]
    if secret {
        std::os::unix::fs::PermissionsExt::set_mode(&mut perm, 0o600);
    }
    #[cfg(not(unix))]
    let _ = secret;
    let done = opts.open(&tmp).and_then(|mut f| {
        f.write_all(text.as_bytes())?;
        f.set_permissions(perm)?;
        f.sync_all()
    });
    done.and_then(|()| std::fs::rename(&tmp, &path)).inspect_err(|_| {
        let _ = std::fs::remove_file(&tmp);
    })
}

/// The same for a file that may not exist yet.
pub fn put(path: &Path, text: &str, secret: bool) -> std::io::Result<()> {
    match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Err(e) if e.kind() != std::io::ErrorKind::AlreadyExists => return Err(e),
        _ => {}
    }
    replace(path, text, secret)
}
