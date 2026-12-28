//! Saving a document without ever leaving it half written. The text goes to a
//! temporary file in the same folder, is flushed to the disk, and then takes
//! the document's place in one step: a crash, a power cut or a full disk
//! leaves either the old document or the new one.
//!
//! The document becomes a new file with the old one's name, so what belongs to
//! the file itself is carried over:
//! - macOS: permissions, owner, group and access list; Finder tags (extended
//!   attributes) and the creation date where the disk can.
//! - Linux: permissions, owner, group, access list and other extended attributes.
//! - Windows: the access rules, owner, integrity label and central access
//!   policy; attributes, alternate streams and creation date.
//!
//! A save never changes who can open the document: when its access rules can't
//! be given to the new file, the document is written in place instead. The
//! temporary file is never open to more people than the document, not even
//! while it's empty. What is lost: other hard links keep the old text; on
//! macOS the Hidden flag and others like it; on Windows the short 8.3 name and
//! NTFS compression.
//!
//! On Windows the owner counts as an access rule, because an owner may always
//! change the others, and so does the integrity label, which keeps out programs
//! trusted less than it says. Windows rarely lets a program make someone else
//! the owner. So a document that someone else owns is written in place, without
//! protection from a crash, as every document was before this module. That
//! includes one owned by the Administrators group (made by a program run as
//! administrator) when MarkCraft isn't run that way.
//!
//! A central access policy (a company's rules for its file servers) counts too.
//! Only an administrator can set one, so it's never copied: a new file gets its
//! folder's, and a document whose own is different is written in place.
//!
//! A document that's deleted or moved while it's being saved comes back with
//! the new text and its own access rules, never a new file's. When it's gone
//! before those are known, or while it's written in place, the save is an error.
//!
//! The one exception to all this is `overwrite`, for places where a file may be
//! changed but not replaced: see `can_overwrite`.

use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

/// Like `std::fs::write`, but the old contents survive a save that fails or is
/// interrupted.
pub fn write(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    write_with(path, contents.as_ref(), replace)
}

/// `write` for settings: they're saved after every small change, often with
/// nothing new in them, and a safe write waits for the disk.
pub fn write_if_changed(path: &Path, contents: impl AsRef<[u8]>) -> Result<()> {
    let bytes = contents.as_ref();
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    write(path, bytes)
}

/// `write`, with the final step given (the tests make it fail).
fn write_with(path: &Path, bytes: &[u8], replace: impl Fn(&Path, &Path) -> Result<()>) -> Result<()> {
    let target = match follow_links(path) {
        // Only the system can follow this link: replacing would need its target's name.
        Err(e) if too_long(&e) => return if path.exists() { overwrite(path, bytes) } else { std::fs::write(path, bytes) },
        r => r?,
    };
    let exists = match std::fs::metadata(&target) {
        // A folder (an error) or a device: nothing to keep safe.
        Ok(m) if !m.is_file() => return std::fs::write(&target, bytes),
        Ok(_) => true,
        Err(e) if e.kind() == ErrorKind::NotFound => false,
        // Rules that even hide the rules: they can't be carried over.
        Err(e) if can_overwrite(&e) => return overwrite(&target, bytes),
        Err(e) => return Err(e),
    };
    // What to do when the document can't be replaced.
    let otherwise = |e: Error| match can_overwrite(&e) {
        true if exists => overwrite(&target, bytes),
        true => create(&target, bytes),
        false if exists => Err(explain(e, &target)),
        false => Err(e),
    };
    // Replacing a file only needs permission for its folder. Opening it for
    // writing (which changes nothing) refuses read-only and locked files. It
    // stays open, so that its rules are known even if it's deleted meanwhile;
    // not on Windows, where an open file is in the way of the new one.
    #[cfg(unix)]
    let mut old = None;
    if exists {
        let opened = patiently(|| open_old(&target)).map_err(|e| explain(e, &target))?;
        #[cfg(unix)]
        {
            old = Some(opened);
        }
        #[cfg(not(unix))]
        drop(opened);
        // A file that may be changed but not deleted can't be replaced, and a
        // temporary file with the same rules couldn't be removed again.
        #[cfg(windows)]
        let deletable = patiently(|| win::open_to_delete(&target));
        #[cfg(target_os = "macos")]
        let deletable = mac::may_delete(&target);
        #[cfg(any(windows, target_os = "macos"))]
        if let Err(e) = deletable {
            return otherwise(e);
        }
    }
    let (temp, file) = match create_temp(&target, exists) {
        Ok(t) => t,
        // The document's own name fits, but none that's free beside it does.
        Err(e) if too_long(&e) => return if exists { overwrite(&target, bytes) } else { create(&target, bytes) },
        Err(e) => return otherwise(e),
    };
    // From here the temporary file is removed whatever goes wrong. (Every step
    // closes it first: Windows won't move or delete a file that's open.)
    #[cfg(windows)]
    let file = if exists {
        match keep(win::carry_over(&target, file, &temp)) {
            Ok(f) => f,
            Err(e) => {
                discard(&temp);
                return otherwise(e);
            }
        }
    } else {
        file
    };
    if let Err(e) = fill(file, bytes) {
        discard(&temp);
        return Err(e);
    }
    #[cfg(unix)]
    let done = match &old {
        Some(old) => carry_over(old, &temp),
        None => Ok(()),
    };
    #[cfg(not(unix))]
    let done = Ok(());
    if let Err(e) = done.and_then(|_| replace(&temp, &target)) {
        discard(&temp);
        return otherwise(e);
    }
    // The new name reaches the disk too. The save has already happened, so a
    // folder that can't be flushed isn't an error.
    #[cfg(unix)]
    if let Some(Ok(d)) = target.parent().map(|d| File::open(if d.as_os_str().is_empty() { Path::new(".") } else { d })) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// The file a link points to (which may not exist yet), so that the link stays
/// a link. Any other path is returned as it is. A "name too long" error means
/// that the target's name can't be written out, though the link may work.
fn follow_links(path: &Path) -> Result<PathBuf> {
    let mut p = path.to_path_buf();
    for _ in 0..40 {
        match std::fs::symlink_metadata(&p) {
            Ok(m) if m.file_type().is_symlink() => {}
            // Joining a link to its folder can make a long name of a short one.
            Err(e) if too_long(&e) => return std::fs::canonicalize(path).map_err(|_| e),
            _ => return Ok(p),
        }
        let to = std::fs::read_link(&p)?;
        p = p.parent().map(|d| d.join(&to)).unwrap_or(to);
    }
    Err(Error::other("too many symbolic links"))
}

/// Whether an error is the system's "name too long".
fn too_long(e: &Error) -> bool {
    // ENAMETOOLONG on macOS and Linux; ERROR_FILENAME_EXCED_RANGE.
    let code = if cfg!(windows) { 206 } else if cfg!(target_os = "macos") { 63 } else { 36 };
    e.raw_os_error() == Some(code)
}

/// Opens the document without changing it. To read as well where that's
/// allowed: copying Finder tags needs it.
fn open_old(target: &Path) -> Result<File> {
    match OpenOptions::new().read(true).write(true).open(target) {
        Err(e) if e.kind() == ErrorKind::PermissionDenied => OpenOptions::new().write(true).open(target),
        r => r,
    }
}

/// Says what happened when a document that was there is gone.
fn explain(e: Error, target: &Path) -> Error {
    if e.kind() == ErrorKind::NotFound && !target.exists() {
        return Error::new(ErrorKind::NotFound, "The document was deleted or moved while it was being saved. Save again to create it.");
    }
    e
}

/// A new, empty file beside `target`. Its name doesn't end like a document's,
/// so the sidebar never lists it. When it's to replace a file, nobody else can
/// open it until it has that file's permissions.
///
/// Where the folder's path is so long that this name doesn't fit, a name no
/// longer than the document's own is used. The error is "name too long" only
/// when there's no such name free (a document called "a").
fn create_temp(target: &Path, private: bool) -> Result<(PathBuf, File)> {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if private {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    #[cfg(windows)]
    if private {
        win::alone(&mut options);
    }
    // Windows: file servers hide names with a dot, and a hidden file can't be copied to.
    let mark = if cfg!(windows) { '~' } else { '.' };
    let room = target.file_name().map_or(0, |n| n.len()).min(12);
    let mut short = None;
    for _ in 0..1000 {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let name = match &short {
            None => format!("{mark}markcraft-{}-{t:x}-{n}.tmp", std::process::id()),
            Some(_) => short_name(mark, (t as u64 / 1000).wrapping_add(n), room),
        };
        let temp = target.with_file_name(name);
        #[cfg(target_os = "macos")]
        let made = if private { mac::create_private(&temp, &options) } else { options.open(&temp) };
        #[cfg(not(target_os = "macos"))]
        let made = options.open(&temp);
        match made {
            Ok(f) => return Ok((temp, f)),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) if too_long(&e) && short.is_none() && room > 1 => short = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(short.unwrap_or_else(|| Error::other("no free name for a temporary file")))
}

/// A name of `len` characters: the mark, then letters and digits. It has no
/// extension, so it isn't a document's either.
fn short_name(mark: char, mut n: u64, len: usize) -> String {
    let mut name = String::from(mark);
    while name.len() < len {
        name.push(char::from(b"0123456789abcdefghijklmnopqrstuvwxyz"[(n % 36) as usize]));
        n /= 36;
    }
    name
}

fn fill(mut file: File, bytes: &[u8]) -> Result<()> {
    file.write_all(bytes)?;
    sync(&file)
}

/// Waits until the file is on the disk. Some network and FUSE disks have no
/// such request; saving there goes on without it.
fn sync(file: &File) -> Result<()> {
    match file.sync_all() {
        // 25 is ENOTTY, macOS's other answer for "not on this disk".
        Err(e) if matches!(e.kind(), ErrorKind::Unsupported | ErrorKind::InvalidInput) || cfg!(target_os = "macos") && e.raw_os_error() == Some(25) => {
            // macOS: sync_all asks the drive to empty its cache; settle for a plain fsync.
            #[cfg(target_os = "macos")]
            mac::fsync(file)?;
            Ok(())
        }
        r => r,
    }
}

/// Gives the temporary file what belongs to the old one, which may have been
/// deleted since it was opened.
#[cfg(unix)]
fn carry_over(from: &File, temp: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt, fchown};
    let old = from.metadata()?;
    let file = OpenOptions::new().write(true).open(temp)?;
    // Tags and the creation date are kept when the disk can; not worth failing a save.
    #[cfg(target_os = "macos")]
    {
        use std::os::macos::fs::FileTimesExt;
        mac::copy_tags(from, &file);
        if let Ok(t) = old.created() {
            let _ = file.set_times(std::fs::FileTimes::new().set_created(t));
        }
    }
    // With another owner or group the same permissions would let in other
    // people and shut out some who had access, so both have to be right.
    let new = file.metadata()?;
    if (new.uid(), new.gid()) != (old.uid(), old.gid()) {
        keep(fchown(&file, Some(old.uid()), Some(old.gid())))?;
    }
    // Before the permissions: these can bring to life an access list that the
    // temporary file got from its folder, and with a list of its own the
    // group's permissions are only its upper limit.
    #[cfg(target_os = "linux")]
    keep(linux::copy_attributes(from, &file))?;
    #[cfg(target_os = "macos")]
    keep(mac::copy_access_list(from, &file))?;
    let mode = old.mode() & 0o777;
    if file.metadata()?.mode() & 0o777 != mode {
        keep(file.set_permissions(std::fs::Permissions::from_mode(mode)))?;
    }
    Ok(())
}

/// Turns the errors that mean "these access rules can't be given to a new
/// file" into the one that lets the document be written in place (see
/// `can_overwrite`). Any other error, known or not, stays what it is.
fn keep<T>(r: Result<T>) -> Result<T> {
    let refused: &[i32] = if cfg!(windows) {
        // ERROR_INVALID_FUNCTION and ERROR_INVALID_PARAMETER (disks without
        // such rules), ERROR_INVALID_LABEL, ERROR_INVALID_OWNER,
        // ERROR_PRIVILEGE_NOT_HELD, ERROR_INVALID_ACL,
        // ERROR_INVALID_SECURITY_DESCR, and ERROR_ENCRYPTION_FAILED from
        // copying an encrypted file.
        &[1, 87, 1299, 1307, 1314, 1336, 1338, 6000]
    } else if cfg!(target_os = "macos") {
        // EINVAL, ENOTSUP and EOPNOTSUPP.
        &[22, 45, 102]
    } else {
        // EINVAL and EOPNOTSUPP.
        &[22, 95]
    };
    r.map_err(|e| {
        // (Without a number it's one of our own.)
        let ours = e.raw_os_error().is_none() && e.kind() == ErrorKind::InvalidInput;
        if ours || e.raw_os_error().is_some_and(|n| refused.contains(&n)) { Error::new(ErrorKind::PermissionDenied, e) } else { e }
    })
}

/// Moves the temporary file over the document in one step.
///
/// Not Windows' ReplaceFileW, although it also keeps rules and streams: it
/// moves the document away before moving the new one in, so a crash (or error
/// 1177) between the two leaves nothing at the document's path.
fn replace(temp: &Path, target: &Path) -> Result<()> {
    patiently(|| std::fs::rename(temp, target))
}

/// Tries again for a moment on Windows, where virus scanners, indexers and
/// another MarkCraft saving the same settings can hold a file briefly.
fn patiently<T>(step: impl Fn() -> Result<T>) -> Result<T> {
    let mut tries = 0;
    loop {
        match step() {
            Err(e) if cfg!(windows) && can_overwrite(&e) && tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            r => return r,
        }
    }
}

/// Removes the temporary file after a save that failed.
fn discard(temp: &Path) {
    let _ = patiently(|| std::fs::remove_file(temp));
}

/// Whether an error means "this file can't be replaced here", which (with a
/// name too long for a temporary file, see `create_temp`) is the only reason to
/// write into the document itself: the folder doesn't allow new files (or macOS
/// gave access to the document but not its folder), the file is someone else's
/// in a shared folder, its access rules can't be given to a new file, it's a
/// mount point, or on Windows another program has it open. Before this module
/// every save worked that way, and refusing would leave no way to save there.
/// Every other error, such as a full, failing or damaged disk, is returned with
/// the document untouched.
fn can_overwrite(e: &Error) -> bool {
    match e.raw_os_error() {
        // ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION, ERROR_NOT_SUPPORTED, ERROR_BUSY.
        Some(n) if cfg!(windows) => [5, 32, 50, 170].contains(&n),
        // EPERM, EACCES, EBUSY, ENOTSUP and EOPNOTSUPP.
        Some(n) if cfg!(target_os = "macos") => [1, 13, 16, 45, 102].contains(&n),
        // EPERM, EACCES, EBUSY and EOPNOTSUPP.
        Some(n) => [1, 13, 16, 95].contains(&n),
        // One of our own, from `keep` or the access rules.
        None => matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::Unsupported | ErrorKind::ResourceBusy),
    }
}

/// Writes into the document itself. A crash in the middle can still mix old
/// and new text, but a full disk can't: the part that needs more room is
/// written first, past the end of the old text, and cut off again if it
/// doesn't fit. A document that's gone is an error: made anew, it would be open
/// to anyone a new file is.
fn overwrite(target: &Path, bytes: &[u8]) -> Result<()> {
    let mut f = OpenOptions::new().write(true).open(target).map_err(|e| explain(e, target))?;
    let old = f.seek(SeekFrom::End(0))?;
    let shared = bytes.len().min(usize::try_from(old).unwrap_or(usize::MAX));
    if shared < bytes.len() {
        if let Err(e) = f.write_all(&bytes[shared..]).and_then(|_| sync(&f)) {
            let _ = f.set_len(old);
            return Err(e);
        }
    }
    f.seek(SeekFrom::Start(0))?;
    f.write_all(&bytes[..shared])?;
    f.set_len(bytes.len() as u64)?;
    sync(&f)
}

/// Makes a new document where a temporary file can't be made (macOS may give
/// access to just the name chosen in the save window).
fn create(target: &Path, bytes: &[u8]) -> Result<()> {
    match OpenOptions::new().write(true).create_new(true).open(target) {
        Ok(f) => fill(f, bytes).inspect_err(|_| discard(target)),
        // Someone else made it just now.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => overwrite(target, bytes),
        Err(e) => Err(e),
    }
}

/// Calls of the macOS system library that Rust's doesn't have.
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::fs::{File, OpenOptions};
    use std::io::{Error, ErrorKind, Result};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    // From <copyfile.h>, <unistd.h>, <fcntl.h> and <sys/acl.h>.
    const COPYFILE_XATTR: u32 = 1 << 2;
    const DELETE_OK: c_int = 1 << 12;
    const O_WRONLY: c_int = 0x1;
    const O_CREAT: c_int = 0x200;
    const O_EXCL: c_int = 0x800;
    const O_CLOEXEC: c_int = 0x0100_0000;
    const FILESEC_MODE: c_int = 4;
    const FILESEC_ACL: c_int = 5;
    const ACL_TYPE_EXTENDED: c_int = 0x100;
    const ACL_FLAG_NO_INHERIT: c_int = 1 << 17;

    mod sys {
        use super::*;
        unsafe extern "C" {
            pub fn fcopyfile(from: c_int, to: c_int, state: *mut c_void, flags: u32) -> c_int;
            pub fn fsync(fd: c_int) -> c_int;
            pub fn access(path: *const c_char, mode: c_int) -> c_int;
            pub fn openx_np(path: *const c_char, flags: c_int, security: *mut c_void) -> c_int;
            pub fn filesec_init() -> *mut c_void;
            pub fn filesec_free(security: *mut c_void);
            pub fn filesec_set_property(security: *mut c_void, property: c_int, value: *const c_void) -> c_int;
            pub fn acl_init(count: c_int) -> *mut c_void;
            pub fn acl_free(object: *mut c_void) -> c_int;
            pub fn acl_get_fd_np(fd: c_int, kind: c_int) -> *mut c_void;
            pub fn acl_set_fd_np(fd: c_int, acl: *mut c_void, kind: c_int) -> c_int;
            pub fn acl_to_text(acl: *mut c_void, len: *mut isize) -> *mut c_char;
            pub fn acl_get_flagset_np(acl: *mut c_void, flags: *mut *mut c_void) -> c_int;
            pub fn acl_add_flag_np(flags: *mut c_void, flag: c_int) -> c_int;
        }
    }

    fn check(result: c_int) -> Result<()> {
        if result < 0 { Err(Error::last_os_error()) } else { Ok(()) }
    }

    fn c_path(p: &Path) -> Result<CString> {
        Ok(CString::new(p.as_os_str().as_bytes())?)
    }

    /// "This disk doesn't have that" (ENOTSUP, EOPNOTSUPP, or an unknown request).
    fn missing(e: &Error) -> bool {
        matches!(e.kind(), ErrorKind::Unsupported | ErrorKind::InvalidInput) || matches!(e.raw_os_error(), Some(45 | 102))
    }

    /// An access list, freed when dropped.
    struct List(*mut c_void);

    impl List {
        fn empty() -> Result<List> {
            // SAFETY: no conditions; a null result is an error.
            let acl = unsafe { sys::acl_init(1) };
            if acl.is_null() { Err(Error::last_os_error()) } else { Ok(List(acl)) }
        }

        /// A file's list; None when it has none.
        fn of(f: &File) -> Result<Option<List>> {
            // SAFETY: the file is open.
            let acl = unsafe { sys::acl_get_fd_np(f.as_raw_fd(), ACL_TYPE_EXTENDED) };
            if !acl.is_null() {
                return Ok(Some(List(acl)));
            }
            let e = Error::last_os_error();
            if e.kind() == ErrorKind::NotFound || missing(&e) { Ok(None) } else { Err(e) }
        }

        fn give_to(&self, f: &File) -> Result<()> {
            // SAFETY: the file is open and the list is valid until it's dropped.
            check(unsafe { sys::acl_set_fd_np(f.as_raw_fd(), self.0, ACL_TYPE_EXTENDED) })
        }

        /// Every entry in words, to compare two lists.
        fn text(&self) -> Result<Vec<u8>> {
            let mut len = 0isize;
            // SAFETY: the list is valid; the text is `len` bytes long and ours to free.
            unsafe {
                let t = sys::acl_to_text(self.0, &mut len);
                if t.is_null() {
                    return Err(Error::last_os_error());
                }
                let v = std::slice::from_raw_parts(t.cast::<u8>(), len as usize).to_vec();
                sys::acl_free(t.cast());
                Ok(v)
            }
        }
    }

    impl Drop for List {
        fn drop(&mut self) {
            // SAFETY: the list came from the system library and is freed once.
            unsafe { sys::acl_free(self.0) };
        }
    }

    /// Whether a file may be deleted, which replacing it needs. The Finder's
    /// lock, access lists and the folder all count.
    pub fn may_delete(p: &Path) -> Result<()> {
        let path = c_path(p)?;
        // SAFETY: the path ends with a zero.
        match check(unsafe { sys::access(path.as_ptr(), DELETE_OK) }) {
            // Then moving the new file in will tell. (Or it's already deleted.)
            Err(e) if missing(&e) || e.kind() == ErrorKind::NotFound => Ok(()),
            r => r,
        }
    }

    /// Makes a new file that only we can open. A folder's access list can apply
    /// to its new files whatever their permissions are, so this one is made
    /// without it: removing it afterwards would leave a moment to open the file.
    pub fn create_private(p: &Path, plain: &OpenOptions) -> Result<File> {
        let made = create_without_list(p);
        // A full disk can fail this after the file is made, and leave it there.
        if made.as_ref().is_err_and(|e| e.kind() != ErrorKind::AlreadyExists) {
            super::discard(p);
        }
        let file = match made {
            // A disk without access lists.
            Err(e) if missing(&e) => plain.open(p)?,
            r => r?,
        };
        // Some disks may add one all the same.
        if let Err(e) = super::keep(copy_list(None, &file)) {
            drop(file);
            super::discard(p);
            return Err(e);
        }
        Ok(file)
    }

    fn create_without_list(p: &Path) -> Result<File> {
        let path = c_path(p)?;
        let list = List::empty()?;
        let mode: u16 = 0o600;
        // SAFETY: every pointer is valid during its call, both properties are
        // copied by filesec_set_property, and the new file is owned by `File`.
        unsafe {
            let mut flags = std::ptr::null_mut();
            check(sys::acl_get_flagset_np(list.0, &mut flags))?;
            check(sys::acl_add_flag_np(flags, ACL_FLAG_NO_INHERIT))?;
            let security = sys::filesec_init();
            if security.is_null() {
                return Err(Error::last_os_error());
            }
            let fd = check(sys::filesec_set_property(security, FILESEC_MODE, (&raw const mode).cast()))
                .and_then(|_| check(sys::filesec_set_property(security, FILESEC_ACL, (&raw const list.0).cast())))
                .and_then(|_| {
                    let fd = sys::openx_np(path.as_ptr(), O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC, security);
                    check(fd).map(|_| fd)
                });
            sys::filesec_free(security);
            Ok(File::from_raw_fd(fd?))
        }
    }

    /// Gives `to` the access list of `from`, or none when that has none.
    pub fn copy_access_list(from: &File, to: &File) -> Result<()> {
        copy_list(List::of(from)?, to)
    }

    fn copy_list(wanted: Option<List>, to: &File) -> Result<()> {
        let words = |l: Option<&List>| l.map(List::text).transpose();
        let who = words(wanted.as_ref())?;
        if words(List::of(to)?.as_ref())? == who {
            return Ok(());
        }
        match wanted {
            Some(l) => l.give_to(to)?,
            None => List::empty()?.give_to(to)?,
        }
        if words(List::of(to)?.as_ref())? == who { Ok(()) } else { Err(Error::new(ErrorKind::PermissionDenied, "the access list wasn't kept")) }
    }

    /// Copies Finder tags and other extended attributes, as far as the disk can.
    pub fn copy_tags(from: &File, to: &File) {
        // SAFETY: both files are open for the whole call; no state is passed.
        unsafe { sys::fcopyfile(from.as_raw_fd(), to.as_raw_fd(), std::ptr::null_mut(), COPYFILE_XATTR) };
    }

    pub fn fsync(file: &File) -> Result<()> {
        // SAFETY: the file is open for the whole call.
        check(unsafe { sys::fsync(file.as_raw_fd()) })
    }
}

/// Linux's extended attributes, which hold access lists too. Rust's library
/// doesn't have these calls.
#[cfg(target_os = "linux")]
mod linux {
    use std::ffi::{CStr, CString, c_char, c_int, c_void};
    use std::fs::File;
    use std::io::{Error, ErrorKind, Result};
    use std::os::fd::AsRawFd;

    pub const ACCESS_LIST: &CStr = c"system.posix_acl_access";
    /// These vouch for the old contents or are dropped by any write: not carried over.
    const OF_THE_CONTENTS: [&CStr; 3] = [c"security.capability", c"security.ima", c"security.evm"];
    const ERANGE: i32 = 34;
    const ENODATA: i32 = 61;

    mod sys {
        use super::*;
        unsafe extern "C" {
            pub fn flistxattr(fd: c_int, list: *mut c_char, size: usize) -> isize;
            pub fn fgetxattr(fd: c_int, name: *const c_char, value: *mut c_void, size: usize) -> isize;
            pub fn fsetxattr(fd: c_int, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int;
            pub fn fremovexattr(fd: c_int, name: *const c_char) -> c_int;
        }
    }

    /// Runs a call that fills a buffer, after asking it how big that must be.
    fn read(call: impl Fn(*mut u8, usize) -> isize) -> Result<Vec<u8>> {
        loop {
            let n = call(std::ptr::null_mut(), 0);
            if n <= 0 {
                return if n == 0 { Ok(Vec::new()) } else { Err(Error::last_os_error()) };
            }
            let mut buf = vec![0u8; n as usize];
            let n = call(buf.as_mut_ptr(), buf.len());
            if n >= 0 {
                buf.truncate(n as usize);
                return Ok(buf);
            }
            // It grew in between: ask again.
            let e = Error::last_os_error();
            if e.raw_os_error() != Some(ERANGE) {
                return Err(e);
            }
        }
    }

    fn names(f: &File) -> Result<Vec<CString>> {
        // SAFETY: the file is open, and the call writes at most `n` bytes to `p`.
        match read(|p, n| unsafe { sys::flistxattr(f.as_raw_fd(), p.cast(), n) }) {
            Ok(list) => Ok(list.split(|&b| b == 0).filter(|s| !s.is_empty()).filter_map(|s| CString::new(s).ok()).collect()),
            // A disk without extended attributes.
            Err(e) if e.kind() == ErrorKind::Unsupported => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    /// An attribute's value; None when the file (or its disk) doesn't have it.
    pub fn get(f: &File, name: &CStr) -> Result<Option<Vec<u8>>> {
        // SAFETY: as above, and the name ends with a zero.
        match read(|p, n| unsafe { sys::fgetxattr(f.as_raw_fd(), name.as_ptr(), p.cast(), n) }) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.raw_os_error() == Some(ENODATA) || e.kind() == ErrorKind::Unsupported => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn set(f: &File, name: &CStr, value: &[u8]) -> Result<()> {
        // SAFETY: the file is open, the name ends with a zero, and the value is read only up to its length.
        let r = unsafe { sys::fsetxattr(f.as_raw_fd(), name.as_ptr(), value.as_ptr().cast(), value.len(), 0) };
        if r == 0 { Ok(()) } else { Err(Error::last_os_error()) }
    }

    /// Gives `to` the attributes of `from`, the access list last.
    pub fn copy_attributes(from: &File, to: &File) -> Result<()> {
        for name in names(from)? {
            if name.as_c_str() == ACCESS_LIST || OF_THE_CONTENTS.contains(&name.as_c_str()) {
                continue;
            }
            let Some(value) = get(from, &name)? else { continue };
            // Security labels are usually right already, and may not be ours to set.
            if !get(to, &name).is_ok_and(|v| v.as_ref() == Some(&value)) {
                set(to, &name, &value)?;
            }
        }
        match (get(from, ACCESS_LIST)?, get(to, ACCESS_LIST)?) {
            (Some(list), _) => set(to, ACCESS_LIST, &list),
            // One it got from its folder, which the document doesn't have.
            // SAFETY: the file is open and the name ends with a zero.
            (None, Some(_)) if unsafe { sys::fremovexattr(to.as_raw_fd(), ACCESS_LIST.as_ptr()) } != 0 => Err(Error::last_os_error()),
            _ => Ok(()),
        }
    }
}

/// Windows' access rules, owners, integrity labels and central access policies. Rust's library doesn't have these calls.
#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use std::fs::{File, OpenOptions};
    use std::io::{Error, ErrorKind, Result};
    use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;

    const DELETE: u32 = 0x0001_0000;
    const WRITE_DAC: u32 = 0x0004_0000;
    const WRITE_OWNER: u32 = 0x0008_0000;
    const GENERIC_READ: u32 = 0x8000_0000;
    const GENERIC_WRITE: u32 = 0x4000_0000;
    // The parts of a security descriptor. Reading them takes no more than
    // reading the file does; setting the owner or label takes WRITE_OWNER.
    // Setting the policy (SCOPE) takes a privilege, so that's never asked for.
    const OWNER_SECURITY_INFORMATION: u32 = 1;
    const DACL_SECURITY_INFORMATION: u32 = 4;
    const LABEL_SECURITY_INFORMATION: u32 = 0x10;
    const SCOPE_SECURITY_INFORMATION: u32 = 0x40;
    const ERROR_INSUFFICIENT_BUFFER: i32 = 122;
    // Bits of a security descriptor's control field.
    const SE_DACL_PRESENT: u16 = 0x0004;
    const SE_DACL_AUTO_INHERIT_REQ: u16 = 0x0100;
    const SE_DACL_AUTO_INHERITED: u16 = 0x0400;
    const SE_DACL_PROTECTED: u16 = 0x1000;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn GetKernelObjectSecurity(handle: *mut c_void, what: u32, descriptor: *mut c_void, size: u32, needed: *mut u32) -> i32;
        fn SetKernelObjectSecurity(handle: *mut c_void, what: u32, descriptor: *const c_void) -> i32;
    }

    /// Opens a file only to see whether it may be deleted, which replacing it needs.
    pub fn open_to_delete(p: &Path) -> Result<File> {
        OpenOptions::new().access_mode(DELETE).open(p)
    }

    /// For a new file: nobody else can open it while this handle is open, and
    /// its access rules, owner and label can be set. (Whoever makes a file gets
    /// all the rights they ask for on it, whatever its folder's rules are.)
    pub fn alone(o: &mut OpenOptions) {
        o.access_mode(GENERIC_READ | GENERIC_WRITE | WRITE_DAC | WRITE_OWNER).share_mode(0);
    }

    /// A file's access rules, owner, label and policy, as a self-relative security
    /// descriptor (which has to start at a multiple of four bytes).
    fn descriptor(f: &File) -> Result<Vec<u32>> {
        const WHAT: u32 = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION | LABEL_SECURITY_INFORMATION | SCOPE_SECURITY_INFORMATION;
        let mut buf: Vec<u32> = Vec::new();
        loop {
            let mut needed = 0u32;
            // SAFETY: the file is open, and the call writes at most the given size to the buffer.
            let ok = unsafe { GetKernelObjectSecurity(f.as_raw_handle().cast(), WHAT, buf.as_mut_ptr().cast(), (buf.len() * 4) as u32, &mut needed) };
            if ok != 0 {
                return Ok(buf);
            }
            let e = Error::last_os_error();
            if e.raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER) || needed as usize <= buf.len() * 4 {
                return Err(e);
            }
            buf = vec![0; (needed as usize).div_ceil(4)];
        }
    }

    /// Everything that decides who has access.
    #[derive(Debug, PartialEq)]
    pub struct Access {
        /// The owner's security ID.
        pub owner: Vec<u8>,
        /// The entries of the integrity label and the central access policy;
        /// empty when there's neither.
        pub label: Vec<u8>,
        /// Whether there is a list at all, and whether the folder's rules are kept out of it.
        control: u16,
        list: Vec<u8>,
    }

    pub fn access(f: &File) -> Result<Access> {
        parse(&descriptor(f)?)
    }

    pub fn parse(descriptor: &[u32]) -> Result<Access> {
        let bytes: Vec<u8> = descriptor.iter().flat_map(|w| w.to_le_bytes()).collect();
        let u16_at = |at: usize| Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
        // Where a part is; zero when it isn't there.
        let place = |at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize);
        let part = || {
            let owner = match place(4)? {
                0 => Vec::new(),
                at => bytes.get(at..at + 8 + 4 * *bytes.get(at + 1)? as usize)?.to_vec(),
            };
            // The label and policy are in a list of their own. No list and an empty one mean the same.
            let mut label = Vec::new();
            let at = place(12)?;
            if at != 0 {
                let mut entry = at + 8;
                for _ in 0..u16_at(at + 4)? {
                    let size = u16_at(entry + 2)? as usize;
                    label.extend(bytes.get(entry..entry + size)?);
                    entry += size;
                }
            }
            let list = match place(16)? {
                0 => Vec::new(),
                at => bytes.get(at..at + u16_at(at + 2)? as usize)?.to_vec(),
            };
            Some(Access { owner, label, control: u16_at(2)? & (SE_DACL_PRESENT | SE_DACL_PROTECTED), list })
        };
        part().ok_or_else(|| Error::new(ErrorKind::PermissionDenied, "unreadable access rules"))
    }

    fn check(f: &File, wanted: &Access) -> Result<()> {
        if access(f)? == *wanted { Ok(()) } else { Err(Error::new(ErrorKind::PermissionDenied, "the access rules weren't kept")) }
    }

    /// Gives the new, still empty file what belonged to the old one, and
    /// returns it opened again for the text. An error means that something
    /// couldn't be kept.
    pub fn carry_over(target: &Path, new: File, temp: &Path) -> Result<File> {
        let old = File::open(target)?;
        let (mut wanted, created) = (descriptor(&old)?, old.metadata()?.created());
        drop(old);
        let who = parse(&wanted)?;
        // Usually both have the same owner, no label and just their folder's
        // rules and policy. If not, they're set while nobody else can have the file open.
        // (Run as administrator, new files can belong to the Administrators
        // group; giving one to the user is allowed.)
        let has = access(&new)?;
        if has != who {
            // The rules every time: a new owner without them would switch off
            // the ones about the owner.
            let mut what = DACL_SECURITY_INFORMATION;
            if has.owner != who.owner {
                what |= OWNER_SECURITY_INFORMATION;
            }
            // (This sets only the label: a different policy stays different,
            // and the check below refuses it.)
            if has.label != who.label {
                what |= LABEL_SECURITY_INFORMATION;
            }
            // Without the request bit Windows forgets which rules are the folder's.
            if (wanted[0] >> 16) as u16 & SE_DACL_AUTO_INHERITED != 0 {
                wanted[0] |= (SE_DACL_AUTO_INHERIT_REQ as u32) << 16;
            }
            // SAFETY: the file is open and the descriptor is one Windows gave us.
            if unsafe { SetKernelObjectSecurity(new.as_raw_handle().cast(), what, wanted.as_ptr().cast()) } == 0 {
                return Err(Error::last_os_error());
            }
            // Before the old text goes in.
            check(&new, &who)?;
        }
        drop(new);
        // Windows' own file copy brings the attributes, alternate streams and
        // encryption; the old text it also brings is cut off again.
        super::patiently(|| std::fs::copy(target, temp))?;
        let file = super::patiently(|| OpenOptions::new().read(true).write(true).open(temp))?;
        check(&file, &who)?;
        file.set_len(0)?;
        if let Ok(t) = created {
            let _ = file.set_times(std::fs::FileTimes::new().set_created(t));
        }
        Ok(file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An empty folder of the test's own, removed when it ends.
    struct Dir(PathBuf);

    impl Dir {
        fn new(name: &str) -> Dir {
            let d = std::env::temp_dir().join(format!("markcraft-safe-write-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&d);
            std::fs::create_dir_all(&d).unwrap();
            Dir(d)
        }
        fn file(&self, name: &str, text: &str) -> PathBuf {
            let p = self.0.join(name);
            std::fs::write(&p, text).unwrap();
            p
        }
        fn names(&self) -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(&self.0).unwrap().flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect();
            v.sort();
            v
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            #[cfg(unix)]
            set_mode(&self.0, 0o700);
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn read(p: &Path) -> String {
        std::fs::read_to_string(p).unwrap()
    }

    #[cfg(unix)]
    fn set_mode(p: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(p, std::fs::Permissions::from_mode(mode)).unwrap();
    }

    #[cfg(unix)]
    fn mode(p: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).unwrap().permissions().mode() & 0o777
    }

    /// For a test this disk can't do. That's a failure on the build server
    /// (which sets CI), and elsewhere a note that the test runner doesn't hide.
    fn not_tested(why: &str) {
        assert!(std::env::var_os("CI").is_none(), "NOT TESTED: {why}");
        let _ = writeln!(std::io::stderr(), "\nNOT TESTED: {why}");
    }

    #[test]
    fn unchanged_settings_arent_written_again() {
        let d = Dir::new("settings");
        let p = d.0.join("state.txt");
        write_if_changed(&p, "theme=dark\n").unwrap();
        // An old date shows whether the file is touched.
        let long_ago = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        OpenOptions::new().write(true).open(&p).unwrap().set_modified(long_ago).unwrap();
        let modified = || std::fs::metadata(&p).unwrap().modified().unwrap();
        write_if_changed(&p, "theme=dark\n").unwrap();
        assert_eq!(modified(), long_ago);
        write_if_changed(&p, "theme=light\n").unwrap();
        assert_ne!(modified(), long_ago);
        assert_eq!(read(&p), "theme=light\n");
        assert_eq!(d.names(), ["state.txt"]);
    }

    #[test]
    fn two_windows_can_save_settings_at_once() {
        let d = Dir::new("two-windows");
        let p = d.0.join("state.txt");
        let text = |who: usize, n: usize| format!("{who} {n}\n").repeat(2000 + 500 * who);
        write(&p, text(0, 0)).unwrap();
        std::thread::scope(|s| {
            for who in 0..2 {
                let (p, text) = (&p, &text);
                s.spawn(move || {
                    for n in 0..40 {
                        write_if_changed(p, text(who, n)).unwrap();
                        // Whoever wrote last, it's all there. (Windows may refuse a read in the middle of a move.)
                        let got = patiently(|| std::fs::read_to_string(p)).unwrap();
                        let mut words = got.lines().next().unwrap().split(' ').map(|w| w.parse().unwrap());
                        assert!(got == text(words.next().unwrap(), words.next().unwrap()), "mixed or cut off");
                    }
                });
            }
        });
        assert_eq!(d.names(), ["state.txt"]);
    }

    #[test]
    fn replaces_the_text_and_leaves_nothing_else() {
        let d = Dir::new("replace");
        let p = d.file("a.md", "a much longer old text\n");
        write(&p, "new\n").unwrap();
        assert_eq!(read(&p), "new\n");
        write(&p, "").unwrap();
        assert_eq!(read(&p), "");
        assert_eq!(d.names(), ["a.md"]);
    }

    #[test]
    fn makes_a_new_file() {
        let d = Dir::new("new");
        let p = d.0.join("Új fájl.md");
        write(&p, "hello").unwrap();
        assert_eq!(read(&p), "hello");
        assert_eq!(d.names().len(), 1);
        // With the permissions any new file gets.
        #[cfg(unix)]
        assert_eq!(mode(&p), mode(&d.file("plain.md", "")));
        // A folder that isn't there is still an error.
        assert_eq!(write(&d.0.join("no/a.md"), "x").unwrap_err().kind(), ErrorKind::NotFound);
    }

    #[test]
    fn a_failed_save_keeps_the_old_text() {
        let d = Dir::new("failed");
        let p = d.file("a.md", "old");
        for kind in [ErrorKind::StorageFull, ErrorKind::QuotaExceeded, ErrorKind::Other] {
            let r = write_with(&p, b"new text", |temp, _| {
                // The whole text is on the disk before the document is touched.
                assert_eq!((read(temp).as_str(), read(&p).as_str()), ("new text", "old"));
                Err(kind.into())
            });
            assert_eq!(r.unwrap_err().kind(), kind);
            assert_eq!(read(&p), "old");
            assert_eq!(d.names(), ["a.md"]);
        }
    }

    #[test]
    fn a_failed_new_file_leaves_nothing() {
        let d = Dir::new("failed-new");
        assert!(write_with(&d.0.join("a.md"), b"new", |_, _| Err(ErrorKind::StorageFull.into())).is_err());
        assert!(d.names().is_empty());
    }

    #[test]
    fn writes_into_a_file_that_cant_be_replaced() {
        let d = Dir::new("in-place");
        let p = d.file("a.md", "old text");
        for new in ["a text longer than the old", "short", "", "again"] {
            write_with(&p, new.as_bytes(), |_, _| Err(ErrorKind::PermissionDenied.into())).unwrap();
            assert_eq!(read(&p), new);
            assert_eq!(d.names(), ["a.md"]);
        }
    }

    #[test]
    fn a_folder_is_an_error() {
        let d = Dir::new("folder");
        assert!(write(&d.0, "x").is_err());
        assert!(d.names().is_empty());
    }

    #[test]
    fn a_read_only_file_is_refused() {
        let d = Dir::new("read-only");
        let p = d.file("a.md", "old");
        let was = std::fs::metadata(&p).unwrap().permissions();
        let mut locked = was.clone();
        locked.set_readonly(true);
        std::fs::set_permissions(&p, locked).unwrap();
        let r = write(&p, "new");
        std::fs::set_permissions(&p, was).unwrap();
        assert_eq!(r.unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!(read(&p), "old");
        assert_eq!(d.names(), ["a.md"]);
    }

    #[test]
    fn the_sidebar_never_lists_the_temporary_file() {
        let d = Dir::new("sidebar");
        let p = d.file("a.md", "old");
        write_with(&p, b"new", |temp, target| {
            let shown: Vec<PathBuf> = crate::files::scan(&d.0).articles.into_iter().map(|a| a.path).collect();
            assert_eq!(shown, [p.clone()]);
            assert_eq!(temp.parent(), target.parent());
            replace(temp, target)
        })
        .unwrap();
        assert_eq!(read(&p), "new");
    }

    #[cfg(unix)]
    #[test]
    fn permissions_are_kept() {
        let d = Dir::new("permissions");
        let p = d.file("a.md", "old");
        for m in [0o600, 0o640, 0o664, 0o755] {
            set_mode(&p, m);
            write(&p, "new").unwrap();
            assert_eq!(mode(&p), m);
        }
    }

    #[cfg(unix)]
    #[test]
    fn links_stay_links() {
        use std::os::unix::fs::symlink;
        let d = Dir::new("links");
        std::fs::create_dir(d.0.join("real")).unwrap();
        let real = d.0.join("real/a.md");
        std::fs::write(&real, "old").unwrap();
        // A link to a link, both relative, and one to a file not there yet.
        symlink("real/a.md", d.0.join("one.md")).unwrap();
        symlink("one.md", d.0.join("two.md")).unwrap();
        symlink("real/later.md", d.0.join("later.md")).unwrap();
        write(&d.0.join("two.md"), "new").unwrap();
        write(&d.0.join("later.md"), "made").unwrap();
        assert_eq!(read(&real), "new");
        assert_eq!(read(&d.0.join("real/later.md")), "made");
        for l in ["one.md", "two.md", "later.md"] {
            assert!(std::fs::symlink_metadata(d.0.join(l)).unwrap().file_type().is_symlink());
        }
        assert_eq!(d.names(), ["later.md", "one.md", "real", "two.md"]);
        // A link to itself is an error, not an endless loop.
        symlink("loop.md", d.0.join("loop.md")).unwrap();
        assert!(write(&d.0.join("loop.md"), "x").is_err());
    }

    #[test]
    fn a_name_as_long_as_the_disk_allows_can_be_saved() {
        let d = Dir::new("long-name");
        // 255 letters: the temporary file's name mustn't be built from it.
        let p = d.file(&format!("{}.md", "n".repeat(252)), "old");
        write(&p, "new").unwrap();
        assert_eq!(read(&p), "new");
        assert_eq!(d.names().len(), 1);
    }

    #[test]
    fn settings_changed_by_another_program_are_written_again() {
        let d = Dir::new("changed-settings");
        let p = d.0.join("state.txt");
        write_if_changed(&p, "theme=dark\n").unwrap();
        // Same length, so only the text itself tells them apart.
        std::fs::write(&p, "theme=blue\n").unwrap();
        write_if_changed(&p, "theme=dark\n").unwrap();
        assert_eq!(read(&p), "theme=dark\n");
        std::fs::remove_file(&p).unwrap();
        write_if_changed(&p, "theme=dark\n").unwrap();
        assert_eq!(read(&p), "theme=dark\n");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_save_through_a_link_changes_nothing() {
        use std::os::unix::fs::symlink;
        let d = Dir::new("failed-link");
        let real = d.file("real.md", "old");
        std::fs::create_dir(d.0.join("folder")).unwrap();
        for (to, link) in [("real.md", "a.md"), ("gone/x.md", "nowhere.md"), ("two.md", "one.md"), ("one.md", "two.md"), ("folder", "dir.md")] {
            symlink(to, d.0.join(link)).unwrap();
        }
        let before = d.names();
        // A full disk, then a read-only document.
        let r = write_with(&d.0.join("a.md"), b"new", |_, _| Err(ErrorKind::StorageFull.into()));
        assert_eq!(r.unwrap_err().kind(), ErrorKind::StorageFull);
        assert_eq!(read(&real), "old");
        set_mode(&real, 0o400);
        assert_eq!(write(&d.0.join("a.md"), "new").unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!((read(&real).as_str(), mode(&real)), ("old", 0o400));
        // Links to a missing folder, to each other and to a folder.
        assert_eq!(write(&d.0.join("nowhere.md"), "new").unwrap_err().kind(), ErrorKind::NotFound);
        assert!(write(&d.0.join("one.md"), "new").is_err());
        assert!(write(&d.0.join("dir.md"), "new").is_err());
        assert_eq!(d.names(), before);
        assert_eq!(std::fs::read_link(d.0.join("a.md")).unwrap(), Path::new("real.md"));
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_takes_no_new_files_still_saves() {
        let d = Dir::new("closed-folder");
        let p = d.file("a.md", "old");
        set_mode(&d.0, 0o500);
        let r = write(&p, "new text");
        let made = write(&d.0.join("b.md"), "x");
        set_mode(&d.0, 0o700);
        r.unwrap();
        assert_eq!(read(&p), "new text");
        // Unless the tests run as root, who may write anywhere.
        if let Err(e) = made {
            assert_eq!(e.kind(), ErrorKind::PermissionDenied);
            assert_eq!(d.names(), ["a.md"]);
        }
    }

    #[test]
    fn rules_that_cant_be_kept_mean_writing_in_place() {
        let d = Dir::new("keep");
        let p = d.file("a.md", "old");
        write_with(&p, b"new", |_, _| keep(Err(ErrorKind::InvalidInput.into()))).unwrap();
        assert_eq!(read(&p), "new");
        // But never when the disk is full.
        let r = write_with(&p, b"newer", |_, _| keep(Err(ErrorKind::StorageFull.into())));
        assert_eq!(r.unwrap_err().kind(), ErrorKind::StorageFull);
        assert_eq!(read(&p), "new");
        assert_eq!(d.names(), ["a.md"]);
    }

    /// An access list as Linux stores it: each entry's kind, permissions and id.
    #[cfg(target_os = "linux")]
    fn access_list(entries: &[(u16, u16, u32)]) -> Vec<u8> {
        let mut v = 2u32.to_le_bytes().to_vec();
        for (kind, perm, id) in entries {
            v.extend(kind.to_le_bytes());
            v.extend(perm.to_le_bytes());
            v.extend(id.to_le_bytes());
        }
        v
    }

    /// The owner reads and writes, user 12345 has `perm`, nobody else anything.
    #[cfg(target_os = "linux")]
    fn shared_with_one(perm: u16) -> Vec<u8> {
        const NONE: u32 = u32::MAX;
        access_list(&[(0x01, 6, NONE), (0x02, perm, 12345), (0x04, 0, NONE), (0x10, perm, NONE), (0x20, 0, NONE)])
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn access_lists_and_attributes_are_kept() {
        let d = Dir::new("access-list");
        let p = d.file("a.md", "old");
        let list = shared_with_one(4);
        let f = File::open(&p).unwrap();
        if let Err(e) = linux::set(&f, linux::ACCESS_LIST, &list).and_then(|_| linux::set(&f, c"user.note", b"blue")) {
            return not_tested(&format!("access lists on Linux: {e}"));
        }
        let check = |p: &Path| {
            let f = File::open(p).unwrap();
            assert_eq!(linux::get(&f, linux::ACCESS_LIST).unwrap().as_ref(), Some(&list));
            assert_eq!(linux::get(&f, c"user.note").unwrap().as_deref(), Some(&b"blue"[..]));
            assert_eq!(mode(p), 0o640);
        };
        check(&p);
        let replaced = std::cell::Cell::new(false);
        write_with(&p, b"new", |temp, target| {
            check(temp);
            replaced.set(true);
            replace(temp, target)
        })
        .unwrap();
        assert!(replaced.get());
        check(&p);
        assert_eq!(read(&p), "new");
        assert_eq!(d.names(), ["a.md"]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_shared_folder_doesnt_open_a_private_file() {
        let d = Dir::new("shared-folder");
        // Made before the folder shares its new files with user 12345.
        let p = d.file("a.md", "old");
        set_mode(&p, 0o640);
        if let Err(e) = linux::set(&File::open(&d.0).unwrap(), c"system.posix_acl_default", &shared_with_one(6)) {
            return not_tested(&format!("a folder's access list on Linux: {e}"));
        }
        let list = |p: &Path| linux::get(&File::open(p).unwrap(), linux::ACCESS_LIST).unwrap();
        assert!(list(&d.file("b.md", "")).is_some());
        // The temporary file gets the folder's list too, but closed to everyone else.
        let (temp, _file) = create_temp(&p, true).unwrap();
        assert_eq!(mode(&temp) & 0o077, 0);
        std::fs::remove_file(temp).unwrap();
        write_with(&p, b"new", |temp, target| {
            assert_eq!((list(temp), mode(temp)), (None, 0o640));
            replace(temp, target)
        })
        .unwrap();
        assert_eq!((list(&p), mode(&p)), (None, 0o640));
        assert_eq!(read(&p), "new");
    }

    /// Runs Windows' own tool for access rules on a file.
    #[cfg(windows)]
    fn icacls(p: &Path, args: &[&str]) -> String {
        let o = std::process::Command::new("icacls").arg(p).args(args).output().unwrap();
        assert!(o.status.success(), "icacls {args:?}: {}{}", String::from_utf8_lossy(&o.stdout), String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).to_string()
    }

    /// A file's access rules as icacls shows them, without the file's name.
    #[cfg(windows)]
    fn rules(p: &Path) -> Vec<String> {
        let out = icacls(p, &[]).replace(&*p.to_string_lossy(), "");
        out.lines().map(|l| l.trim().to_string()).filter(|l| l.contains(":(")).collect()
    }

    /// Leaves a file or folder with this one access rule. `/inheritance:r` only
    /// removes the rules marked as the folder's, and in some folders (such as
    /// the build server's temporary one) new files get them without that mark.
    /// `/reset` marks them.
    #[cfg(windows)]
    fn only(p: &Path, rule: &str) {
        icacls(p, &["/reset"]);
        icacls(p, &["/inheritance:r", "/grant:r", rule]);
        assert_eq!(rules(p).len(), 1, "{:?}", rules(p));
    }

    #[cfg(windows)]
    #[test]
    fn rules_attributes_and_streams_are_kept() {
        use std::os::windows::fs::MetadataExt;
        let d = Dir::new("rules");
        let stream = |p: &Path| PathBuf::from(format!("{}:note", p.display()));
        // The folder's rules alone, one more (Guests may read), and only its own.
        let cases: [&dyn Fn(&Path); 3] = [&|_| {}, &|p| drop(icacls(p, &["/grant", "*S-1-5-32-546:(R)"])), &|p| only(p, "*S-1-1-0:(M)")];
        for (k, change) in cases.iter().enumerate() {
            let p = d.file(&format!("{k}.md"), "old text");
            if let Err(e) = std::fs::write(stream(&p), "blue") {
                return not_tested(&format!("alternate streams on Windows: {e}"));
            }
            let plain = rules(&p);
            change(&p);
            if k > 0 {
                assert_ne!(rules(&p), plain);
            }
            // Hidden, which mustn't stop a save either.
            assert!(std::process::Command::new("attrib").arg("+H").arg(&p).status().unwrap().success());
            let (before, created) = (rules(&p), std::fs::metadata(&p).unwrap().created().unwrap());
            assert!(!before.is_empty());
            let replaced = std::cell::Cell::new(false);
            write_with(&p, b"new", |temp, target| {
                assert_eq!(rules(temp), before);
                assert_eq!(read(temp), "new");
                replaced.set(true);
                replace(temp, target)
            })
            .unwrap();
            // Not by writing in place, which would keep everything anyway.
            assert!(replaced.get());
            assert_eq!(rules(&p), before);
            assert_eq!(read(&p), "new");
            assert_eq!(read(&stream(&p)), "blue");
            let m = std::fs::metadata(&p).unwrap();
            assert_eq!(m.file_attributes() & 2, 2);
            assert_eq!(m.created().unwrap(), created);
        }
        assert_eq!(d.names(), ["0.md", "1.md", "2.md"]);
    }

    #[cfg(windows)]
    fn access(p: &Path) -> win::Access {
        win::access(&File::open(p).unwrap()).unwrap()
    }

    /// Saves a file, checking that it's as well protected before and after the
    /// new text takes its place. Whether it was replaced, not written in place.
    #[cfg(windows)]
    fn save_keeps_access(p: &Path) -> bool {
        let before = access(p);
        let replaced = std::cell::Cell::new(false);
        write_with(p, b"new", |temp, target| {
            assert_eq!(access(temp), before);
            replaced.set(true);
            replace(temp, target)
        })
        .unwrap();
        assert_eq!(access(p), before);
        assert_eq!(read(p), "new");
        replaced.get()
    }

    #[cfg(windows)]
    #[test]
    fn our_own_files_are_replaced() {
        let d = Dir::new("own");
        let p = d.file("a.md", "old");
        assert!(save_keeps_access(&p));
        // Ours by name. Run as administrator (as on the build server), new
        // files can belong to the Administrators group instead.
        let o = std::process::Command::new("whoami").args(["/user", "/fo", "csv", "/nh"]).output().unwrap();
        let who = String::from_utf8_lossy(&o.stdout).to_string();
        let sid = who.trim().trim_end_matches('"').rsplit('"').next().unwrap();
        assert!(sid.starts_with("S-1-"), "{who}");
        let p = d.file("b.md", "old");
        icacls(&p, &["/setowner", &format!("*{sid}")]);
        assert!(save_keeps_access(&p));
        assert_eq!(d.names(), ["a.md", "b.md"]);
    }

    #[cfg(windows)]
    #[test]
    fn someone_elses_file_stays_theirs() {
        let d = Dir::new("owner");
        let p = d.file("a.md", "old");
        let ours = access(&p).owner;
        // Windows itself. Only an administrator can do this.
        let o = std::process::Command::new("icacls").arg(&p).args(["/setowner", "*S-1-5-18"]).output().unwrap();
        if !o.status.success() || access(&p).owner == ours {
            return not_tested(&format!("a file of another owner on Windows: {}", String::from_utf8_lossy(&o.stderr)));
        }
        // Written in place, unless this process may give files away. Either way it's still theirs.
        save_keeps_access(&p);
        assert_ne!(access(&p).owner, ours);
        assert_eq!(d.names(), ["a.md"]);
    }

    #[cfg(windows)]
    #[test]
    fn integrity_labels_are_kept() {
        let d = Dir::new("label");
        // Low, and High, which only an administrator can set.
        for level in ["L", "H"] {
            let p = d.file(&format!("{level}.md"), "old");
            let plain = rules(&p);
            let o = std::process::Command::new("icacls").arg(&p).args(["/setintegritylevel", level]).output().unwrap();
            if !o.status.success() || access(&p).label.is_empty() {
                not_tested(&format!("integrity label {level} on Windows: {}", String::from_utf8_lossy(&o.stderr)));
                continue;
            }
            let before = rules(&p);
            assert_ne!(before, plain, "icacls shows the label");
            // A label no higher than our own can be given to the new file.
            assert!(save_keeps_access(&p));
            assert_eq!(rules(&p), before);
        }
    }

    /// Made by hand: setting a real policy takes a company network.
    #[cfg(windows)]
    #[test]
    fn a_central_access_policy_counts_as_an_access_rule() {
        // An entry: its type, flags and size, an access mask and a security ID.
        let entry = |kind: u8, mask: u32, authority: u8, id: u32| {
            let mut e = vec![kind, 0, 20, 0];
            e.extend(mask.to_le_bytes());
            e.extend([1, 1, 0, 0, 0, 0, 0, authority]);
            e.extend(id.to_le_bytes());
            e
        };
        let list = |entries: &[Vec<u8>]| {
            let all = entries.concat();
            let mut l = vec![2, 0];
            l.extend((8 + all.len() as u16).to_le_bytes());
            l.extend((entries.len() as u32).to_le_bytes());
            l.extend(all);
            l
        };
        // Owned by Windows and open to everyone, with these entries in the system list.
        let file = |system: &[Vec<u8>]| {
            let owner = [1, 1, 0, 0, 0, 0, 0, 5, 18, 0, 0, 0];
            let (rules, system) = (list(&[entry(0, 0x001f_01ff, 1, 0)]), if system.is_empty() { Vec::new() } else { list(system) });
            let system_at = if system.is_empty() { 0 } else { 32 + rules.len() as u32 };
            let mut d = vec![1, 0];
            d.extend((0x8004 | if system.is_empty() { 0 } else { 0x10u16 }).to_le_bytes());
            for at in [20, 0, system_at, 32] {
                d.extend(at.to_le_bytes());
            }
            d.extend(owner);
            d.extend(rules);
            d.extend(system);
            let words: Vec<u32> = d.chunks(4).map(|w| u32::from_le_bytes(w.try_into().unwrap())).collect();
            win::parse(&words).unwrap()
        };
        // SYSTEM_MANDATORY_LABEL_ACE_TYPE (Low) and SYSTEM_SCOPED_POLICY_ID_ACE_TYPE.
        let label = entry(0x11, 1, 16, 0x1000);
        let policy = |id| entry(0x13, 0, 17, id);
        assert!(file(&[]).label.is_empty());
        assert_eq!(file(&[policy(1)]).label, policy(1));
        assert_eq!(file(&[policy(1)]), file(&[policy(1)]));
        assert_ne!(file(&[policy(1)]), file(&[]));
        assert_ne!(file(&[policy(1)]), file(&[policy(2)]));
        assert_eq!(file(&[label.clone(), policy(1)]).label, [label.clone(), policy(1)].concat());
        assert_ne!(file(&[label.clone(), policy(1)]), file(&[label]));
    }

    #[cfg(windows)]
    #[test]
    fn a_file_that_may_not_be_deleted_is_written_in_place() {
        let d = Dir::new("no-delete");
        let p = d.file("a.md", "old");
        // Everyone may read and write here, but not delete.
        only(&d.0, "*S-1-1-0:(OI)(CI)(RX,W)");
        assert_eq!(rules(&p).len(), 1, "{:?}", rules(&p));
        let r = write_with(&p, b"new", |_, _| panic!("can't be replaced"));
        let names = d.names();
        icacls(&d.0, &["/reset", "/T"]);
        r.unwrap();
        assert_eq!(read(&p), "new");
        assert_eq!(names, ["a.md"]);
    }

    /// Runs one of macOS's own tools on a file.
    #[cfg(target_os = "macos")]
    fn tool(cmd: &str, args: &[&str], p: &Path) -> String {
        let o = std::process::Command::new(cmd).args(args).arg(p).output().unwrap();
        assert!(o.status.success(), "{cmd} {args:?}: {}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8_lossy(&o.stdout).to_string()
    }

    /// A file's access list as `ls` shows it, one line for each entry.
    #[cfg(target_os = "macos")]
    fn list(p: &Path) -> Vec<String> {
        tool("/bin/ls", &["-led"], p).lines().skip(1).map(|l| l.trim().to_string()).collect()
    }

    #[cfg(target_os = "macos")]
    fn inode(p: &Path) -> u64 {
        use std::os::unix::fs::MetadataExt;
        std::fs::metadata(p).unwrap().ino()
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn tags_access_list_and_creation_date_are_kept() {
        let d = Dir::new("tags");
        let p = d.file("a.md", "old");
        set_mode(&p, 0o640);
        tool("/usr/bin/xattr", &["-w", "com.example.tag", "blue"], &p);
        tool("/bin/chmod", &["+a", "everyone deny execute"], &p);
        tool("/bin/chmod", &["+a", "everyone allow read"], &p);
        let (before, was) = (list(&p), inode(&p));
        assert_eq!(before.len(), 2);
        let created = std::fs::metadata(&p).unwrap().created().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_with(&p, b"new", |temp, target| {
            assert_eq!((list(temp), mode(temp)), (before.clone(), 0o640));
            replace(temp, target)
        })
        .unwrap();
        // Replaced, not written in place, which would keep everything anyway.
        assert_ne!(inode(&p), was);
        assert_eq!((list(&p), mode(&p)), (before, 0o640));
        assert_eq!(read(&p), "new");
        assert_eq!(tool("/usr/bin/xattr", &["-p", "com.example.tag"], &p).trim(), "blue");
        assert_eq!(std::fs::metadata(&p).unwrap().created().unwrap(), created);
        assert_eq!(d.names(), ["a.md"]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_shared_folder_doesnt_open_a_private_file() {
        let d = Dir::new("shared-folder");
        // Made before the folder lets everyone read its new files.
        let p = d.file("a.md", "old");
        set_mode(&p, 0o600);
        tool("/bin/chmod", &["+a", "everyone allow read,file_inherit"], &d.0);
        assert_eq!(list(&d.file("b.md", "")).len(), 1);
        // Closed from the start, before there's any text in it.
        let (temp, _file) = create_temp(&p, true).unwrap();
        assert_eq!((list(&temp), mode(&temp)), (vec![], 0o600));
        std::fs::remove_file(temp).unwrap();
        let was = inode(&p);
        write_with(&p, b"new", |temp, target| {
            assert_eq!((list(temp), mode(temp)), (vec![], 0o600));
            replace(temp, target)
        })
        .unwrap();
        assert_ne!(inode(&p), was);
        assert_eq!((list(&p), mode(&p)), (vec![], 0o600));
        assert_eq!(read(&p), "new");
        // A new document does get the folder's rules, like any other new file.
        write(&d.0.join("c.md"), "x").unwrap();
        assert_eq!(list(&d.0.join("c.md")), list(&d.0.join("b.md")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_whose_rules_cant_be_copied_is_written_in_place() {
        let d = Dir::new("in-place-rules");
        // The first may not be deleted, so not replaced; of the second not even
        // the rules may be read, so they can't be given to a new file.
        for rule in ["everyone deny delete", "everyone deny readsecurity"] {
            let p = d.file("a.md", "old");
            let was = inode(&p);
            tool("/bin/chmod", &["+a", rule], &p);
            let r = write_with(&p, b"new text", |_, _| panic!("{rule}: mustn't be replaced"));
            tool("/bin/chmod", &["-N"], &p);
            r.unwrap();
            assert_eq!((read(&p).as_str(), inode(&p)), ("new text", was));
            assert_eq!(d.names(), ["a.md"]);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_of_a_group_we_arent_in_is_written_in_place() {
        use std::os::unix::fs::{MetadataExt, chown};
        // New files get their folder's group, and /tmp's is the system's own.
        let folder = PathBuf::from(format!("/private/tmp/markcraft-safe-write-group-{}", std::process::id()));
        if let Err(e) = std::fs::create_dir(&folder) {
            return not_tested(&format!("a file of another group: {e}"));
        }
        let d = Dir(folder);
        let p = d.file("a.md", "old");
        set_mode(&p, 0o640);
        let ours: u32 = String::from_utf8(std::process::Command::new("/usr/bin/id").arg("-g").output().unwrap().stdout).unwrap().trim().parse().unwrap();
        chown(&d.0, None, Some(ours)).unwrap();
        let theirs = std::fs::metadata(&p).unwrap().gid();
        if chown(d.file("b.md", ""), None, Some(theirs)).is_ok() {
            return not_tested("a file of another group: we're in that group");
        }
        std::fs::remove_file(d.0.join("b.md")).unwrap();
        let was = inode(&p);
        write_with(&p, b"new", |_, _| panic!("mustn't be replaced")).unwrap();
        let m = std::fs::metadata(&p).unwrap();
        assert_eq!((m.ino(), m.gid(), mode(&p)), (was, theirs, 0o640));
        assert_eq!(read(&p), "new");
        assert_eq!(d.names(), ["a.md"]);
    }

    #[test]
    fn a_document_deleted_mid_save_never_comes_back_more_open() {
        let d = Dir::new("deleted");
        let text = "new text ".repeat(350_000);
        let (mut back, mut errors) = (0, 0);
        for _ in 0..20 {
            let p = d.file("a.md", "old");
            #[cfg(unix)]
            set_mode(&p, 0o600);
            #[cfg(windows)]
            only(&p, "*S-1-1-0:(M)");
            #[cfg(windows)]
            let before = rules(&p);
            let r = std::thread::scope(|s| {
                // Deletes the document as soon as the temporary file is there.
                s.spawn(|| {
                    let start = std::time::Instant::now();
                    while d.names().len() < 2 && start.elapsed().as_secs() < 5 {}
                    let _ = patiently(|| std::fs::remove_file(&p));
                });
                write(&p, &text)
            });
            match r {
                Ok(()) if p.exists() => {
                    back += 1;
                    assert!(read(&p) == text);
                    #[cfg(unix)]
                    assert_eq!(mode(&p), 0o600);
                    #[cfg(windows)]
                    assert_eq!(rules(&p), before);
                    std::fs::remove_file(&p).unwrap();
                }
                // Deleted just after it was saved.
                Ok(()) => {}
                Err(e) => {
                    errors += 1;
                    // (Windows refuses a file that's just being deleted.)
                    let refused = cfg!(windows) && e.kind() == ErrorKind::PermissionDenied;
                    assert!(refused || e.kind() == ErrorKind::NotFound, "{e}");
                }
            }
            assert!(d.names().is_empty(), "{:?}", d.names());
        }
        assert!(back + errors > 0, "never deleted in the middle");
        // Its rules are known from the start here, so the text is never refused.
        #[cfg(unix)]
        assert_eq!(errors, 0);
    }

    #[test]
    fn writing_in_place_never_makes_a_file() {
        let d = Dir::new("gone");
        let p = d.file("a.md", "old");
        // Deleted, and then the document can't be replaced.
        let r = write_with(&p, b"new", |_, target| {
            std::fs::remove_file(target).unwrap();
            Err(ErrorKind::PermissionDenied.into())
        });
        let e = r.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::NotFound);
        assert!(e.to_string().contains("Save again"), "{e}");
        assert!(d.names().is_empty());
        assert_eq!(keep::<()>(Err(ErrorKind::NotFound.into())).unwrap_err().kind(), ErrorKind::NotFound);
    }

    #[test]
    fn an_unknown_error_never_means_writing_in_place() {
        let d = Dir::new("unknown-errors");
        let p = d.file("a.md", "old");
        // Damaged, failing, unplugged or full disks, and numbers nobody uses.
        let numbers: &[i32] = if cfg!(windows) {
            &[21, 23, 39, 112, 1117, 1392, 1393, 99_999]
        } else if cfg!(target_os = "macos") {
            &[5, 6, 19, 28, 69, 70, 83, 9999]
        } else {
            &[5, 6, 19, 28, 74, 116, 117, 122, 9999]
        };
        for &n in numbers {
            for kept in [true, false] {
                let r = write_with(&p, b"new", |_, _| {
                    let e = Err(Error::from_raw_os_error(n));
                    if kept { keep(e) } else { e }
                });
                assert_eq!(r.unwrap_err().raw_os_error(), Some(n));
                assert_eq!(read(&p), "old", "error {n}");
            }
        }
        assert_eq!(d.names(), ["a.md"]);
    }

    #[test]
    fn short_names_are_never_a_documents() {
        for len in 2..=12 {
            let name = short_name('.', 123_456_789, len);
            assert_eq!(name.len(), len);
            assert_eq!(Path::new(&name).extension(), None);
        }
        assert_ne!(short_name('.', 1, 4), short_name('.', 2, 4));
    }

    /// A new folder inside `dir` whose path leaves room for `room` more bytes.
    #[cfg(unix)]
    fn deep_folder(dir: &Path, room: usize) -> PathBuf {
        // The system's limit, less the zero at the end.
        let limit = if cfg!(target_os = "macos") { 1023 } else { 4095 };
        std::fs::create_dir_all(dir).unwrap();
        // Without links (macOS's /tmp is one): what they stand for counts too.
        let mut p = dir.canonicalize().unwrap();
        loop {
            let left = limit - room - p.as_os_str().len();
            if left == 0 {
                break;
            }
            // Never leaves just one byte, which is no room for a name.
            let n = (left - 1).min(if left - 1 > 200 && left - 1 < 203 { 100 } else { 200 });
            p.push("d".repeat(n));
        }
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn the_longest_paths_can_be_saved() {
        use std::os::unix::fs::{MetadataExt, symlink};
        let d = Dir::new("long-path");
        let ino = |p: &Path| std::fs::metadata(p).unwrap().ino();
        let folder = deep_folder(&d.0, "/a.md".len());
        let p = folder.join("a.md");
        // One more byte and the system refuses it.
        assert!(too_long(&std::fs::write(folder.join("ab.md"), "").unwrap_err()));
        write(&p, "new file").unwrap();
        assert_eq!(read(&p), "new file");
        set_mode(&p, 0o600);
        let was = ino(&p);
        write(&p, "changed").unwrap();
        assert_eq!((read(&p).as_str(), mode(&p)), ("changed", 0o600));
        // Still replaced, not written in place.
        assert_ne!(ino(&p), was);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        // No other name is as short as this one: written in place.
        let folder = deep_folder(&d.0.join("one"), "/a".len());
        let p = folder.join("a");
        write(&p, "new file").unwrap();
        let was = ino(&p);
        write(&p, "changed").unwrap();
        assert_eq!((read(&p).as_str(), ino(&p)), ("changed", was));
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        // A link whose folder and target together are too long.
        let folder = deep_folder(&d.0.join("link"), "/l.md".len());
        std::fs::create_dir(folder.parent().unwrap().join("e")).unwrap();
        for name in ["there.md", "not-yet.md"] {
            let real = folder.parent().unwrap().join("e").join(name);
            let link = folder.join("l.md");
            symlink(Path::new("../e").join(name), &link).unwrap();
            if name == "there.md" {
                std::fs::write(&real, "old").unwrap();
            }
            write(&link, "new").unwrap();
            assert_eq!(read(&real), "new");
            assert!(std::fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
            std::fs::remove_file(link).unwrap();
        }
    }

    #[cfg(windows)]
    #[test]
    fn long_paths_can_be_saved() {
        let d = Dir::new("long-path");
        // On both sides of the old limit of 260: the document's path fits, the temporary file's doesn't.
        for total in [240, 255, 259, 300, 1000] {
            let mut folder = d.0.join(total.to_string());
            while folder.as_os_str().len() + 60 < total {
                folder.push("d".repeat((total - folder.as_os_str().len() - 10).min(50)));
            }
            std::fs::create_dir_all(&folder).unwrap();
            let p = folder.join(format!("{}.md", "a".repeat(total - folder.as_os_str().len() - 4)));
            assert_eq!(p.as_os_str().len(), total);
            write(&p, "new file").unwrap();
            write(&p, "changed").unwrap();
            assert_eq!(read(&p), "changed");
            assert_eq!(std::fs::read_dir(&folder).unwrap().flatten().filter(|e| e.path().is_file()).count(), 1);
        }
    }
}
