//! Saving a document without ever leaving it half written. The text goes to a
//! temporary file in the same folder, is flushed to the disk, and then takes
//! the document's place in one step: a crash, a power cut or a full disk
//! leaves either the old document or the new one.
//!
//! The document becomes a new file with the old one's name, so what belongs to
//! the file itself is carried over:
//! - macOS: permissions, owner, group and access list; Finder tags (extended
//!   attributes), the Hidden flag and the creation date where the disk can.
//! - Linux: permissions, owner, group, access list and other extended attributes.
//! - Windows: the access rules, owner, integrity label and central access
//!   policy; attributes, alternate streams and creation date.
//!
//! A save never changes who can open the document: when its access rules can't
//! be given to the new file, the document is written in place instead. The
//! temporary file is never open to more people than the document, not even
//! while it's empty. What is lost: other hard links keep the old text; on
//! Windows the short 8.3 name and NTFS compression.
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
//!
//! A crash can leave the temporary file behind: see `clear_leftovers`.

use crate::line_endings::{Endings, plain};
use std::fs::{File, OpenOptions};
use std::io::{Error, ErrorKind, Result, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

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
    write_steps(path, bytes, |_| {}, replace)
}

/// `write_with`, telling first when a new document is about to be made without a temporary file.
#[cfg_attr(not(target_os = "macos"), allow(unused_variables))]
fn write_steps(path: &Path, bytes: &[u8], before_direct: impl Fn(&Path), replace: impl Fn(&Path, &Path) -> Result<()>) -> Result<()> {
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
    // In a folder that takes new files but lets none be deleted, a temporary
    // file would stay for good.
    #[cfg(target_os = "macos")]
    if !exists && mac::keeps_every_file(folder_of(&target)) {
        before_direct(&target);
        return create_new(&target, bytes);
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
    #[cfg(target_os = "macos")]
    let about = old.as_ref().and_then(|f| f.metadata().ok());
    if let Err(e) = done.and_then(|_| replace(&temp, &target)) {
        discard(&temp);
        return otherwise(e);
    }
    // ExFAT disks take the Hidden flag away when a name loses its dot.
    #[cfg(target_os = "macos")]
    if let Some(about) = about {
        mac::restore_flags(&about, &target);
    }
    // The new name reaches the disk too. The save has already happened, so a
    // folder that can't be flushed isn't an error.
    #[cfg(unix)]
    if let Ok(d) = File::open(folder_of(&target)) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// The folder a file is in, as a path that can be opened.
fn folder_of(file: &Path) -> &Path {
    file.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or(Path::new("."))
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

/// How a temporary file's name starts. Windows: file servers hide names with a
/// dot, and a hidden file can't be copied to.
const MARK: char = if cfg!(windows) { '~' } else { '.' };

/// A temporary file's name: who makes it, when (in nanoseconds), a number, and
/// the session it's from (see made_here.rs).
fn session_name(process: u32, time: u128, n: u64, session: u64) -> String {
    temp_name(process, time, n).replace(".tmp", &format!("-{session:016x}.tmp"))
}

/// The name MarkCraft 1.2.4 gave one, without a session.
fn temp_name(process: u32, time: u128, n: u64) -> String {
    format!("{MARK}markcraft-{process}-{time:x}-{n}.tmp")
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
    let room = target.file_name().map_or(0, |n| n.len()).min(12);
    let mut short = None;
    for _ in 0..1000 {
        let t = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let name = match &short {
            None => session_name(std::process::id(), t, n, crate::made_here::session()),
            Some(_) => short_name(MARK, (t as u64 / 1000).wrapping_add(n), room),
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
        // (None of these flags stops the file from being changed or moved.)
        mac::copy_flags(&old, &file);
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
    match create_new(target, bytes) {
        // Someone else made it just now.
        Err(e) if e.kind() == ErrorKind::AlreadyExists => overwrite(target, bytes),
        r => r,
    }
}

/// Makes a new document without a temporary file. One that's already there is an error.
fn create_new(target: &Path, bytes: &[u8]) -> Result<()> {
    let file = OpenOptions::new().write(true).create_new(true).open(target)?;
    fill(file, bytes).inspect_err(|_| discard(target))
}

// -------------------------------------------------------------- leftovers

/// What is saved in a folder, and so what a temporary file left there holds.
#[derive(Clone, Copy, PartialEq)]
pub enum Holds {
    Documents,
    Settings,
    Drafts,
}

/// How old a temporary file must be before it counts as left behind.
const LEFT_AFTER: Duration = Duration::from_secs(86_400);

/// Clears away the temporary files that a crash or a power cut left in this
/// folder (not in the ones inside it). One that may hold a document's text is
/// moved to `drafts`, where only this person can open it; settings and empty
/// ones are deleted. Returns how many were moved.
///
/// Left alone: files with any other name, files younger than a day, other
/// people's (and all files on disks that don't really know whose they are),
/// and those that can't be read or deleted. `running` says whether
/// the MarkCraft with this process id is still running, or with None whether
/// any other one is: a save can take days if the computer sleeps in the middle.
///
/// This is for MarkCraft's own folders. It doesn't ask which computer made a
/// leftover: see `clear_made_here`.
pub fn clear_leftovers(folder: &Path, holds: Holds, drafts: &Path, running: impl Fn(Option<u32>) -> bool) -> usize {
    let ours = |f: &File, p: &Path| Ok(owners_count(f, p)? && is_ours(f, drafts)?);
    let remove = |p: &Path| patiently(|| std::fs::remove_file(p));
    clear_with(folder, holds, drafts, running, &Steps { ours: &ours, settle: &sync_folder, remove: &remove })
}

/// `clear_leftovers` for a document's folder, which other people and computers
/// may share: only what a session that `made_here` knows has left. Names
/// without a session (short ones, and MarkCraft 1.2.4's) don't say, so those
/// files stay.
pub fn clear_made_here(folder: &Path, drafts: &Path, running: impl Fn(Option<u32>) -> bool, made_here: impl Fn(u64) -> bool) -> usize {
    let ours = |f: &File, p: &Path| Ok(owners_count(f, p)? && is_ours(f, drafts)?);
    let remove = |p: &Path| patiently(|| std::fs::remove_file(p));
    clear_known(folder, Holds::Documents, drafts, running, |s| s.is_some_and(&made_here), &Steps { ours: &ours, settle: &sync_folder, remove: &remove })
}

/// The steps of clearing that the tests replace.
struct Steps<'a> {
    /// Whether a leftover is this person's, for certain.
    ours: &'a dyn Fn(&File, &Path) -> Result<bool>,
    /// Waits until the names in a folder are on the disk.
    settle: &'a dyn Fn(&Path) -> Result<()>,
    remove: &'a dyn Fn(&Path) -> Result<()>,
}

fn clear_with(folder: &Path, holds: Holds, drafts: &Path, running: impl Fn(Option<u32>) -> bool, steps: &Steps) -> usize {
    clear_known(folder, holds, drafts, running, |_| true, steps)
}

/// `known` says whether files from this session (if the name has one) may be cleared.
fn clear_known(folder: &Path, holds: Holds, drafts: &Path, running: impl Fn(Option<u32>) -> bool, known: impl Fn(Option<u64>) -> bool, steps: &Steps) -> usize {
    let Ok(list) = std::fs::read_dir(folder) else { return 0 };
    let now = SystemTime::now();
    // (A time in the future is a clock that was wrong: not old.)
    let old = |t: SystemTime| now.duration_since(t).is_ok_and(|age| age > LEFT_AFTER);
    let mut moved = 0;
    for entry in list.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str().filter(|n| n.starts_with(MARK)) else { continue };
        let made = parse_temp_name(name);
        // Both times, since Windows' file copy gives a temporary file the document's date for a moment.
        if made.is_some_and(|(_, t, _)| !old(t)) || made.is_none() && !could_be_short_name(name) {
            continue;
        }
        if !known(made.and_then(|m| m.2)) {
            continue;
        }
        let path = folder.join(name);
        // The file itself, not what a link points to.
        let Ok(found) = std::fs::symlink_metadata(&path) else { continue };
        let Some(written) = found.modified().ok().filter(|t| found.is_file() && old(*t)) else { continue };
        if made.is_none() && !(is_short_name(name, written) && only_short_names_fit(folder)) || running(made.map(|m| m.0)) {
            continue;
        }
        if clear(&path, &found, written, holds, drafts, steps).unwrap_or(false) {
            moved += 1;
        }
    }
    moved
}

/// The process id, time and session (if it has one) in a temporary file's name;
/// None for any other name.
fn parse_temp_name(name: &str) -> Option<(u32, SystemTime, Option<u64>)> {
    let mut parts = name.strip_prefix(MARK)?.strip_prefix("markcraft-")?.strip_suffix(".tmp")?.split('-');
    let process = parts.next()?.parse().ok()?;
    let time = u64::from_str_radix(parts.next()?, 16).ok()?;
    let n = parts.next()?.parse().ok()?;
    let session = parts.next().map(|s| u64::from_str_radix(s, 16)).transpose().ok()?;
    // Made again it must be the same, so nothing else is taken for one ("+1", "007").
    let again = match session {
        Some(s) => session_name(process, time.into(), n, s),
        None => temp_name(process, time.into(), n),
    };
    (again == name).then(|| (process, UNIX_EPOCH + Duration::from_nanos(time), session))
}

/// Whether `short_name` could have made this. Names under 8 characters say too
/// little about their time to tell them from other people's (".env").
fn could_be_short_name(name: &str) -> bool {
    (8..=12).contains(&name.len()) && name[1..].bytes().all(|b| b.is_ascii_digit() || b.is_ascii_lowercase())
}

/// Whether the time in a short name is when the file was written: a name like
/// ".profile" looks the same otherwise.
fn is_short_name(name: &str, written: SystemTime) -> bool {
    let Ok(written) = written.duration_since(UNIX_EPOCH) else { return false };
    // Microseconds; the name has only as many of the last digits as fit.
    let made = name[1..].bytes().rev().fold(0, |n, b| n * 36 + u64::from(if b.is_ascii_digit() { b - b'0' } else { b - b'a' + 10 }));
    let span = 36u64.pow(name.len() as u32 - 1);
    // Up to a minute later, or a little earlier on disks that round their dates.
    let early = 3_000_000;
    (written.as_micros() as u64 % span + span + early - made) % span <= early + 60_000_000
}

/// Whether the folder's path is so long that `create_temp` uses short names.
fn only_short_names_fit(folder: &Path) -> bool {
    let longest = session_name(u32::MAX, u64::MAX.into(), u64::MAX, u64::MAX);
    std::fs::symlink_metadata(folder.join(longest)).is_err_and(|e| too_long(&e))
}

/// Moves one leftover to Drafts (true) or deletes it (false). After an error it's still where it was.
fn clear(path: &Path, found: &std::fs::Metadata, written: SystemTime, holds: Holds, drafts: &Path, steps: &Steps) -> Result<bool> {
    // Until the end, so that no other window copies it too. One that waited
    // here finds it gone.
    let _turn = Turn::wait(drafts);
    let mut file = open_found(path, found)?;
    if !(steps.ours)(&file, path)? {
        return Err(ErrorKind::PermissionDenied.into());
    }
    #[cfg(windows)]
    drop(win::open_to_delete(path)?);
    #[cfg(target_os = "macos")]
    mac::may_delete(path)?;
    let mut bytes = Vec::new();
    std::io::Read::read_to_end(&mut file, &mut bytes)?;
    drop(file);
    let text = match std::str::from_utf8(&bytes) {
        Ok(t) => t,
        // Cut off in the middle of a letter.
        Err(e) if e.error_len().is_none() => std::str::from_utf8(&bytes[..e.valid_up_to()]).unwrap_or_default(),
        // Not something MarkCraft writes.
        Err(e) => return Err(Error::new(ErrorKind::InvalidData, e)),
    };
    if text.is_empty() || is_our_own_data(text, holds) {
        return (steps.remove)(path).map(|_| false);
    }
    // A copy, so that it gets no access rules from the old place and can come
    // from another disk. The original goes only once the copy is on the disk.
    let draft = drafts.join(format!("{LEFT}{:016x}.md", crate::extras::new_draft_id()));
    let about = draft.with_extension("info");
    let from = std::path::absolute(folder_of(path))?.to_string_lossy().replace(['\n', '\r'], " ");
    let when = written.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    // With the line ends that open documents have, and a note of the file's own.
    // (Which lines end how in a file with both kinds only its text can say.)
    let crlf = Endings::of(text) == Endings::Crlf;
    let kept = if crlf { plain(text) } else { text.into() };
    let copied = write_private(&about, format!("title={UNFINISHED}\nfrom={from}\nwritten={when}\n{}", if crlf { CRLF_NOTE } else { "" }).as_bytes())
        .and_then(|_| write_private(&draft, kept.as_bytes()))
        .and_then(|_| (steps.settle)(drafts));
    let r = match copied {
        // An error doesn't always mean that nothing was deleted, and another
        // window can have been first (if there was no taking turns): the copy
        // only goes if the original is surely still there.
        Ok(()) => (steps.remove)(path).or_else(|e| if still_holds(path, found, &bytes) { Err(e) } else { Ok(()) }),
        Err(e) => Err(e),
    };
    if let Err(e) = r {
        discard(&draft);
        discard(&about);
        return Err(e);
    }
    Ok(true)
}

/// One window's turn to clear a leftover into this Drafts folder, until it's
/// dropped. It also ends with the program, however that stops.
struct Turn {
    #[cfg(unix)]
    folder: File,
    #[cfg(windows)]
    _turn: win::Turn,
}

impl Turn {
    /// Waits for the others. None where the system can't do this: clearing goes
    /// on all the same, since text that's kept twice is better than text that's lost.
    fn wait(drafts: &Path) -> Option<Turn> {
        #[cfg(unix)]
        {
            // The folder itself is locked: no file is needed for it.
            let folder = File::open(drafts).ok()?;
            while let Err(e) = folder.lock() {
                if e.kind() != ErrorKind::Interrupted {
                    return None;
                }
            }
            Some(Turn { folder })
        }
        #[cfg(windows)]
        {
            win::Turn::wait(drafts).ok().map(|t| Turn { _turn: t })
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = drafts;
            None
        }
    }
}

#[cfg(unix)]
impl Drop for Turn {
    fn drop(&mut self) {
        // (Outright: a program that's just being started can have the folder open too.)
        let _ = self.folder.unlock();
    }
}

/// Whether the file that was found is still there, with this in it.
fn still_holds(path: &Path, found: &std::fs::Metadata, bytes: &[u8]) -> bool {
    let mut now = Vec::new();
    open_found(path, found).and_then(|mut f| std::io::Read::read_to_end(&mut f, &mut now)).is_ok() && now == bytes
}

/// Waits until a folder's list of names is on the disk, where the system can do that.
fn sync_folder(folder: &Path) -> Result<()> {
    #[cfg(unix)]
    sync(&File::open(folder)?)?;
    #[cfg(windows)]
    {
        // FILE_FLAG_BACKUP_SEMANTICS opens a folder. Not every disk or user may do this.
        let mut options = OpenOptions::new();
        std::os::windows::fs::OpenOptionsExt::custom_flags(options.write(true), 0x0200_0000);
        let _ = options.open(folder).and_then(|f| f.sync_all());
    }
    Ok(())
}

/// Whether the disk a file is on keeps track of owners, in a way that means
/// something on this computer. Network disks, and those that ignore owners or
/// have none, can show everybody's files as ours. Only what's known to be right
/// counts: anything else, or not knowing, is a no.
fn owners_count(file: &File, path: &Path) -> Result<bool> {
    #[cfg(target_os = "macos")]
    let r = mac::owners_count(file);
    #[cfg(target_os = "linux")]
    let r = linux::owners_count(file);
    #[cfg(windows)]
    let r = win::owners_count(path);
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    let r = Ok(false);
    let _ = (file, path);
    r
}

/// Opens the very file that was found, and never what a link put there since points to.
fn open_found(path: &Path, found: &std::fs::Metadata) -> Result<File> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        // FILE_FLAG_OPEN_REPARSE_POINT: a link itself.
        std::os::windows::fs::OpenOptionsExt::custom_flags(&mut options, 0x0020_0000);
    }
    let file = options.open(path)?;
    let now = file.metadata()?;
    #[cfg(unix)]
    let same = {
        use std::os::unix::fs::MetadataExt;
        (now.dev(), now.ino()) == (found.dev(), found.ino())
    };
    #[cfg(not(unix))]
    let same = now.is_file() && now.len() == found.len();
    if same { Ok(file) } else { Err(ErrorKind::NotFound.into()) }
}

/// Whether a leftover is this person's own, with nothing about it that a copy
/// in `drafts` would protect less.
#[cfg(unix)]
fn is_ours(file: &File, _drafts: &Path) -> Result<bool> {
    use std::os::unix::fs::MetadataExt;
    unsafe extern "C" {
        safe fn geteuid() -> u32;
    }
    Ok(file.metadata()?.uid() == geteuid())
}

#[cfg(windows)]
fn is_ours(file: &File, drafts: &Path) -> Result<bool> {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_ENCRYPTED: u32 = 0x4000;
    // Who owns the files we make, which can be the Administrators group.
    let (temp, new) = create_temp(&drafts.join("owner"), true)?;
    let ours = win::access(&new);
    drop(new);
    discard(&temp);
    let its = win::access(file)?;
    Ok(its.owner == ours?.owner && its.label.is_empty() && file.metadata()?.file_attributes() & FILE_ATTRIBUTE_ENCRYPTED == 0)
}

/// What the note about a leftover in Drafts calls it.
pub const UNFINISHED: &str = "Unfinished save";
/// Its line when all the lines ended with `\r\n`; the text in Drafts has `\n`.
pub const CRLF_NOTE: &str = "endings=crlf\n";

/// How the names of leftovers in Drafts start, so that they're known without the note.
pub const LEFT: &str = "left-";

/// Whether a leftover is surely one of MarkCraft's own settings files, or what
/// it notes about a draft. Anything else, also one of those cut off early,
/// could be a document.
fn is_our_own_data(text: &str, holds: Holds) -> bool {
    let mut lines = text.lines();
    let mut next = |start: &str| lines.next().and_then(|l| l.strip_prefix(start));
    let number = |v: Option<&str>| v.is_some_and(|v| v.parse::<u64>().is_ok());
    match holds {
        Holds::Documents => false,
        Holds::Settings => {
            // Keys of the outermost level.
            let has = |key: &str| text.contains(&format!("\n  \"{key}\": "));
            // state.txt, agents.json and agent-sessions.json.
            next("theme=").is_some() && next("sidebar=").is_some()
                || text.starts_with("{\n  \"") && has("auto_commands") && has("auto_edits")
                || text.starts_with("{\n  \"active\": ") && text.lines().skip(2).map(str::trim_end).take(2).eq(["  \"sessions\": [", "    {"]) && text.contains("\n      \"agent\": ")
        }
        Holds::Drafts if !text.ends_with('\n') => false,
        Holds::Drafts if text.starts_with(&format!("title={UNFINISHED}\nfrom=")) => {
            next("title=");
            next("from=");
            // (And when it was shown, if it was.)
            number(next("written=")) && lines.next().is_none_or(|l| number(l.strip_prefix("shown="))) && lines.next().is_none()
        }
        Holds::Drafts => {
            let start = next("title=").is_some() && number(next("owner="));
            let mut line = lines.next();
            if line.is_some_and(|l| l.starts_with("path=")) {
                line = lines.next();
            }
            // (And that an assistant was at work on the file, if one was.)
            start && line.is_none_or(|l| l == "assistant=1") && lines.next().is_none()
        }
    }
}

/// Makes a file that nobody else can open.
pub fn write_private(target: &Path, bytes: &[u8]) -> Result<()> {
    let (temp, file) = create_temp(target, true)?;
    fill(file, bytes).and_then(|_| replace(&temp, target)).inspect_err(|_| discard(&temp))
}

/// The folder a document is really in, which is where its temporary files are.
pub fn real_folder(document: &Path) -> Option<PathBuf> {
    follow_links(document).ok().map(|p| folder_of(&p).to_path_buf())
}

/// Calls of the macOS system library that Rust's doesn't have.
#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::{CString, c_char, c_int, c_void};
    use std::fs::{File, Metadata, OpenOptions};
    use std::io::{Error, ErrorKind, Result};
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::macos::fs::MetadataExt;
    use std::os::unix::ffi::OsStrExt;
    use std::path::Path;

    // From <copyfile.h>, <unistd.h>, <fcntl.h> and <sys/acl.h>.
    const COPYFILE_XATTR: u32 = 1 << 2;
    const DELETE_OK: c_int = 1 << 12;
    const RMFILE_OK: c_int = 1 << 14;
    /// UF_NODUMP and UF_HIDDEN: the flags that are the user's to set and only
    /// say something about the file. Not carried over: the lock and append-only
    /// (such files can't be saved), what the system notes for itself
    /// (compressed, tracked, not downloaded), and the administrator's.
    const FLAGS_TO_KEEP: u32 = 0x1 | 0x8000;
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
            // (Intel Macs also have an older one, with a smaller structure.)
            #[cfg_attr(target_arch = "x86_64", link_name = "fstatfs$INODE64")]
            pub fn fstatfs(fd: c_int, about: *mut Disk) -> c_int;
            pub fn fchflags(fd: c_int, flags: u32) -> c_int;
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

    /// `struct statfs` of <sys/mount.h>.
    #[repr(C)]
    pub struct Disk {
        _sizes: [u64; 6],
        _id_owner_and_kind: [u32; 4],
        flags: u32,
        _variant: u32,
        kind: [u8; 16],
        _names_and_more: [u8; 2080],
    }

    /// Only the Mac's own disk formats, not over a network, not on something
    /// that's carried from one computer to another, and not when the disk is
    /// set to ignore owners (as others are unless someone changes that).
    pub fn owners_count(f: &File) -> Result<bool> {
        const MNT_REMOVABLE: u32 = 0x200;
        const MNT_LOCAL: u32 = 0x1000;
        const MNT_IGNORE_OWNERSHIP: u32 = 0x20_0000;
        // SAFETY: every field may be zero; the file is open and the structure is as big as the system's.
        let disk = unsafe {
            let mut disk: Disk = std::mem::zeroed();
            check(sys::fstatfs(f.as_raw_fd(), &mut disk))?;
            disk
        };
        let known = [&b"apfs\0"[..], b"hfs\0"].iter().any(|k| disk.kind.starts_with(k));
        Ok(known && disk.flags & (MNT_LOCAL | MNT_REMOVABLE | MNT_IGNORE_OWNERSHIP) == MNT_LOCAL)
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

    /// Whether a folder lets no new file be deleted again: by its own access
    /// list or flags, or by a rule that its new files get. (If that rule is
    /// about someone else, a new document is only written less carefully.)
    pub fn keeps_every_file(folder: &Path) -> bool {
        let Ok(path) = c_path(folder) else { return false };
        // SAFETY: the path ends with a zero.
        if let Err(e) = check(unsafe { sys::access(path.as_ptr(), RMFILE_OK) }) {
            return matches!(e.kind(), ErrorKind::PermissionDenied);
        }
        let rules = File::open(folder).and_then(|f| List::of(&f)?.map(|l| l.text()).transpose());
        // One line for each entry: kind, id, name, number, "deny,file_inherit", "write,delete".
        rules.ok().flatten().is_some_and(|text| {
            String::from_utf8_lossy(&text).lines().any(|l| {
                let mut parts = l.rsplit(':');
                let (what, how) = (parts.next().unwrap_or_default(), parts.next().unwrap_or_default());
                let has = |list: &str, word: &str| list.trim_matches('\0').split(',').any(|w| w == word);
                has(what, "delete") && has(how, "deny") && has(how, "file_inherit")
            })
        })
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

    /// Copies the Hidden flag and the like, as far as the disk can.
    pub fn copy_flags(from: &Metadata, to: &File) {
        let flags = from.st_flags() & FLAGS_TO_KEEP;
        let has = if flags == 0 { return } else { to.metadata().map(|m| m.st_flags()) };
        if let Ok(has) = has && has & flags != flags {
            // SAFETY: the file is open for the whole call.
            unsafe { sys::fchflags(to.as_raw_fd(), has | flags) };
        }
    }

    /// `copy_flags` for a file that has just been moved into place.
    pub fn restore_flags(from: &Metadata, p: &Path) {
        if from.st_flags() & FLAGS_TO_KEEP != 0
            && let Ok(f) = File::open(p)
        {
            copy_flags(from, &f);
        }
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
    use std::ffi::{CStr, CString, c_char, c_int, c_long, c_void};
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
            pub fn fstatfs(fd: c_int, about: *mut c_long) -> c_int;
            pub fn flistxattr(fd: c_int, list: *mut c_char, size: usize) -> isize;
            pub fn fgetxattr(fd: c_int, name: *const c_char, value: *mut c_void, size: usize) -> isize;
            pub fn fsetxattr(fd: c_int, name: *const c_char, value: *const c_void, size: usize, flags: c_int) -> c_int;
            pub fn fremovexattr(fd: c_int, name: *const c_char) -> c_int;
        }
    }

    /// Only disk formats that store each file's owner. Not network disks, FUSE,
    /// or FAT and the like, where a mount option decides.
    pub fn owners_count(f: &File) -> Result<bool> {
        // From <linux/magic.h>: ext2 to ext4, XFS, Btrfs, F2FS, ZFS, bcachefs, tmpfs and overlayfs.
        const KNOWN: [u32; 8] = [0xef53, 0x5846_5342, 0x9123_683e, 0xf2f5_2010, 0x2fc1_2fc1, 0xca45_1a4e, 0x0102_1994, 0x794c_7630];
        // `struct statfs` starts with the disk's kind, and is much smaller than this.
        let mut about = [0 as c_long; 64];
        // SAFETY: the file is open and the buffer is big enough.
        if unsafe { sys::fstatfs(f.as_raw_fd(), about.as_mut_ptr()) } != 0 {
            return Err(Error::last_os_error());
        }
        Ok(KNOWN.contains(&(about[0] as u32)))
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

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn CreateMutexW(rules: *const c_void, mine: i32, name: *const u16) -> *mut c_void;
        fn WaitForSingleObject(handle: *mut c_void, milliseconds: u32) -> u32;
        fn ReleaseMutex(handle: *mut c_void) -> i32;
        fn CloseHandle(handle: *mut c_void) -> i32;
        fn GetVolumePathNameW(path: *const u16, root: *mut u16, len: u32) -> i32;
        fn GetDriveTypeW(root: *const u16) -> u32;
        fn GetVolumeInformationW(root: *const u16, name: *mut u16, name_len: u32, serial: *mut u32, longest: *mut u32, flags: *mut u32, kind: *mut u16, kind_len: u32) -> i32;
    }

    /// See `super::Turn`. Windows doesn't lock folders, so this is a mutex named
    /// after the folder. Only the thread that waited may end it, so it can't be
    /// sent to another (nor can its pointer).
    pub struct Turn(*mut c_void);

    impl Turn {
        pub fn wait(drafts: &Path) -> Result<Turn> {
            use std::hash::{DefaultHasher, Hash, Hasher};
            const INFINITE: u32 = u32::MAX;
            const WAIT_OBJECT_0: u32 = 0;
            // The one before stopped in the middle, and it's our turn.
            const WAIT_ABANDONED: u32 = 0x80;
            let mut hash = DefaultHasher::new();
            std::fs::canonicalize(drafts)?.hash(&mut hash);
            // Global: for all of a person's sessions on this computer.
            let name: Vec<u16> = format!("Global\\MarkCraft-clearing-{:016x}", hash.finish()).encode_utf16().chain([0]).collect();
            // SAFETY: the name ends with a zero, and null stands for the usual access rules.
            let mutex = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
            if mutex.is_null() {
                return Err(Error::last_os_error());
            }
            // SAFETY: the handle is open, and closed once: here or when the turn ends.
            unsafe {
                if !matches!(WaitForSingleObject(mutex, INFINITE), WAIT_OBJECT_0 | WAIT_ABANDONED) {
                    let e = Error::last_os_error();
                    CloseHandle(mutex);
                    return Err(e);
                }
            }
            Ok(Turn(mutex))
        }
    }

    impl Drop for Turn {
        fn drop(&mut self) {
            // SAFETY: this thread has the mutex, and the handle is still open.
            unsafe {
                ReleaseMutex(self.0);
                CloseHandle(self.0);
            }
        }
    }

    /// Only a drive that's built in (not a network or removable one) and has access rules.
    pub fn owners_count(p: &Path) -> Result<bool> {
        use std::os::windows::ffi::OsStrExt;
        const DRIVE_FIXED: u32 = 3;
        const FILE_PERSISTENT_ACLS: u32 = 8;
        // Where it really is, whatever links and drive letters lead there.
        let path: Vec<u16> = std::fs::canonicalize(p)?.as_os_str().encode_wide().chain([0]).collect();
        let mut root = vec![0u16; path.len() + 2];
        // SAFETY: the path ends with a zero, and the call writes at most the given length.
        if unsafe { GetVolumePathNameW(path.as_ptr(), root.as_mut_ptr(), root.len() as u32) } == 0 {
            return Err(Error::last_os_error());
        }
        // "\\?\C:\" is "C:\", which every version of these calls takes.
        let start = if root.get(5) == Some(&u16::from(b':')) { 4 } else { 0 };
        let mut flags = 0;
        // SAFETY: the root ends with a zero; the parts that aren't asked for are null.
        unsafe {
            let null = std::ptr::null_mut();
            if GetDriveTypeW(root[start..].as_ptr()) != DRIVE_FIXED {
                return Ok(false);
            }
            if GetVolumeInformationW(root[start..].as_ptr(), null, 0, null.cast(), null.cast(), &mut flags, null, 0) == 0 {
                return Err(Error::last_os_error());
            }
        }
        Ok(flags & FILE_PERSISTENT_ACLS != 0)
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
pub(crate) mod tests {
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

    /// A time so many seconds ago.
    fn ago(seconds: u64) -> SystemTime {
        SystemTime::now() - Duration::from_secs(seconds)
    }

    const DAY: u64 = 86_400;

    /// The name a temporary file made at this time by MarkCraft 4000000001 has.
    fn name_from(t: SystemTime) -> String {
        temp_name(4_000_000_001, t.duration_since(UNIX_EPOCH).unwrap().as_nanos(), 7)
    }

    /// Makes a file last written at this time.
    fn dated(p: &Path, text: impl AsRef<[u8]>, t: SystemTime) {
        std::fs::write(p, text).unwrap();
        OpenOptions::new().write(true).open(p).unwrap().set_modified(t).unwrap();
    }

    /// A folder with a Drafts folder beside it.
    struct Left {
        dir: Dir,
        folder: PathBuf,
        drafts: PathBuf,
    }

    impl Left {
        fn new(name: &str) -> Left {
            let dir = Dir::new(name);
            let (folder, drafts) = (dir.0.join("docs"), dir.0.join("drafts"));
            std::fs::create_dir(&folder).unwrap();
            std::fs::create_dir(&drafts).unwrap();
            Left { dir, folder, drafts }
        }
        /// Leaves a temporary file from two days ago.
        fn leave(&self, text: impl AsRef<[u8]>) -> PathBuf {
            let t = ago(2 * DAY);
            let p = self.folder.join(name_from(t));
            dated(&p, text, t);
            p
        }
        fn clear(&self, holds: Holds) -> usize {
            clear_leftovers(&self.folder, holds, &self.drafts, |_| false)
        }
        /// The texts in Drafts, checking that there's nothing else but their notes.
        fn drafts(&self) -> Vec<String> {
            let files: Vec<PathBuf> = std::fs::read_dir(&self.drafts).unwrap().flatten().map(|e| e.path()).collect();
            let of = |x: &str| files.iter().filter(|f| f.extension().is_some_and(|e| e == x)).collect::<Vec<_>>();
            assert_eq!((of("md").len(), of("info").len()), (files.len() / 2, files.len().div_ceil(2)), "{files:?}");
            let mut texts: Vec<String> = of("md").into_iter().map(|f| read(f)).collect();
            texts.sort();
            texts
        }
        fn count(&self) -> usize {
            std::fs::read_dir(&self.folder).unwrap().count()
        }
    }

    #[test]
    fn a_leftover_is_moved_to_drafts() {
        let l = Left::new("left");
        let p = l.leave("# My words\r\nmore\r\n");
        #[cfg(unix)]
        set_mode(&p, 0o644);
        assert_eq!(l.clear(Holds::Documents), 1);
        assert!(!p.exists());
        assert_eq!(l.drafts(), ["# My words\nmore\n"]);
        for f in std::fs::read_dir(&l.drafts).unwrap().flatten().map(|e| e.path()) {
            #[cfg(unix)]
            assert_eq!(mode(&f), 0o600);
            if f.extension().unwrap() == "info" {
                assert!(read(&f).contains(&format!("\nfrom={}\n", l.folder.display())), "{}", read(&f));
            }
        }
        // Nothing more to do.
        assert_eq!((l.clear(Holds::Documents), l.count()), (0, 0));
    }

    #[test]
    fn a_leftover_cut_off_in_a_letter_keeps_its_text() {
        let l = Left::new("left-cut");
        l.leave(&"naïve é".as_bytes()[.."naïve é".len() - 1]);
        assert_eq!(l.clear(Holds::Documents), 1);
        assert_eq!(l.drafts(), ["naïve "]);
        // Something that was never text isn't ours; an empty one has nothing to keep.
        let p = l.leave(b"\xff\xfe\x00text");
        assert_eq!((l.clear(Holds::Documents), p.exists()), (0, true));
        let empty = l.leave("");
        assert_eq!((l.clear(Holds::Documents), empty.exists(), l.drafts().len()), (0, false, 1));
    }

    #[test]
    fn only_old_leftovers_with_our_exact_name_are_touched() {
        let l = Left::new("left-names");
        let old = ago(2 * DAY);
        let ours = name_from(old);
        let time = old.duration_since(UNIX_EPOCH).unwrap().as_nanos();
        // Two that are less than a day old by one of their times (Windows copies
        // the document's date to a temporary file), and one from the future.
        dated(&l.folder.join(name_from(ago(DAY - 60))), "x", old);
        dated(&l.folder.join(&ours), "x", ago(DAY - 60));
        dated(&l.folder.join(name_from(SystemTime::now() + Duration::from_secs(9 * DAY))), "x", old);
        // Names that are nearly ours.
        let mark = MARK;
        for name in [
            format!("{ours}.md"),
            format!("x{ours}"),
            ours[1..].to_string(),
            ours.replace(".tmp", ".TMP"),
            format!("{mark}markcraft-notes.tmp"),
            format!("{mark}markcraft-1-{time:x}.tmp"),
            format!("{mark}markcraft-1-{time:x}-0-0.tmp"),
            format!("{mark}markcraft-01-{time:x}-0.tmp"),
            format!("{mark}markcraft-+1-{time:x}-0.tmp"),
            format!("{mark}markcraft-1-{time:X}-0.tmp"),
            format!("{mark}markcraft-1-{time:x}-x.tmp"),
            format!("{mark}markcraft-99999999999-{time:x}-0.tmp"),
            format!("{mark}zshrc"),
            format!("{mark}profile"),
            format!("{mark}gitconfig"),
            // What a short name would be, where there's room for a long one.
            short_name(mark, (time / 1000) as u64, 12),
        ] {
            // (Windows takes "a.TMP" for "a.tmp".)
            if !l.folder.join(&name).exists() {
                dated(&l.folder.join(&name), "x", old);
            }
        }
        // A folder with our name, and one inside with a leftover.
        let inner = l.folder.join(temp_name(2, time, 0));
        std::fs::create_dir(&inner).unwrap();
        dated(&inner.join(&ours), "x", old);
        let before = l.count();
        assert!(before >= 18);
        assert_eq!(l.clear(Holds::Documents), 0);
        assert_eq!((l.count(), l.drafts().len()), (before, 0));
        assert!(inner.join(&ours).exists());
    }

    #[test]
    fn a_save_in_progress_is_left_alone() {
        let l = Left::new("left-running");
        let p = l.leave("text");
        let asked = std::cell::Cell::new(None);
        let clear = |running: bool| {
            clear_leftovers(&l.folder, Holds::Documents, &l.drafts, |id| {
                asked.set(id);
                running
            })
        };
        assert_eq!((clear(true), p.exists(), asked.get()), (0, true, Some(4_000_000_001)));
        assert_eq!((clear(false), p.exists()), (1, false));
        // One that's just being made, by whatever process.
        write_with(&l.folder.join("a.md"), b"new", |temp, target| {
            assert_eq!((clear(false), temp.exists()), (0, true));
            replace(temp, target)
        })
        .unwrap();
        assert_eq!(read(&l.folder.join("a.md")), "new");
    }

    #[test]
    fn settings_leftovers_are_deleted() {
        let l = Left::new("left-settings");
        for text in [
            "theme=dark\nsidebar=1\n",
            "{\n  \"agents\": [],\n  \"auto_commands\": false,\n  \"auto_edits\": false,\n  \"op",
            "{\n  \"active\": 0,\n  \"sessions\": [\n    {\n      \"agent\": 0,\n      \"it",
        ] {
            let p = l.leave(text);
            assert_eq!((l.clear(Holds::Settings), p.exists(), l.drafts().len()), (0, false, 0), "{text}");
        }
        for text in ["title=a.md\nowner=12\npath=/x/a.md\n", "title=a.md\nowner=12\npath=/x/a.md\nassistant=1\n"] {
            let p = l.leave(text);
            assert_eq!((l.clear(Holds::Drafts), p.exists(), l.drafts().len()), (0, false, 0), "{text}");
        }
        // What isn't surely settings is kept, and so is the same text in a document's folder.
        for (holds, text) in [
            (Holds::Settings, "# Someone's document\n"),
            (Holds::Drafts, "theme=dark\n"),
            (Holds::Drafts, "title=a.md\nowner=12\nand more\n"),
            (Holds::Documents, "{\n  \"a\": 1\n}"),
            (Holds::Documents, "title=b.md\nowner=12\n"),
        ] {
            l.leave(text);
            assert_eq!((l.clear(holds), l.count()), (1, 0), "{text}");
        }
        assert_eq!(l.drafts().len(), 5);
    }

    #[test]
    fn a_leftover_that_cant_be_moved_stays() {
        let l = Left::new("left-stuck");
        let p = l.leave("my words");
        // No Drafts folder to move it to.
        std::fs::remove_dir(&l.drafts).unwrap();
        assert_eq!((l.clear(Holds::Documents), read(&p).as_str()), (0, "my words"));
        std::fs::create_dir(&l.drafts).unwrap();
        // It may not be deleted: no copy stays in Drafts either.
        #[cfg(unix)]
        set_mode(&l.folder, 0o500);
        #[cfg(windows)]
        {
            only(&l.folder, "*S-1-1-0:(OI)(CI)(RX,W)");
            icacls(&p, &["/reset"]);
            assert_eq!(rules(&p).len(), 1, "{:?}", rules(&p));
        }
        let can_anyway = cfg!(unix) && std::fs::write(l.folder.join("x"), "").is_ok();
        let moved = l.clear(Holds::Documents);
        #[cfg(unix)]
        set_mode(&l.folder, 0o700);
        #[cfg(windows)]
        icacls(&l.folder, &["/reset", "/T"]);
        if can_anyway {
            return not_tested("a leftover that can't be deleted: this user may delete anything");
        }
        assert_eq!((moved, read(&p).as_str(), l.drafts().len()), (0, "my words", 0));
        assert_eq!(std::fs::read_dir(&l.drafts).unwrap().count(), 0);
    }

    #[test]
    fn a_leftover_of_someone_else_isnt_ours() {
        let l = Left::new("left-owner");
        assert!(is_ours(&File::open(l.leave("x")).unwrap(), &l.drafts).unwrap());
        // A file of the system's.
        let theirs = if cfg!(windows) { "C:\\Windows\\win.ini" } else { "/etc/hosts" };
        #[cfg(unix)]
        let same = {
            use std::os::unix::fs::MetadataExt;
            std::fs::metadata(theirs).unwrap().uid() == std::fs::metadata(&l.drafts).unwrap().uid()
        };
        #[cfg(windows)]
        let same = access(Path::new(theirs)).owner == access(&l.dir.file("x", "")).owner;
        if same {
            return not_tested("someone else's leftover: the tests run as the system's own user");
        }
        assert!(!is_ours(&File::open(theirs).unwrap(), &l.drafts).unwrap());
        assert_eq!(std::fs::read_dir(&l.drafts).unwrap().count(), 0);
    }

    #[cfg(unix)]
    #[test]
    fn links_with_our_name_are_never_followed() {
        let l = Left::new("left-links");
        let real = l.dir.file("real.md", "someone's document");
        OpenOptions::new().write(true).open(&real).unwrap().set_modified(ago(3 * DAY)).unwrap();
        let link = l.folder.join(name_from(ago(2 * DAY)));
        std::os::unix::fs::symlink(&real, &link).unwrap();
        assert_eq!((l.clear(Holds::Documents), l.count(), l.drafts().len()), (0, 1, 0));
        // Not even when it takes a leftover's place after that was looked at.
        let found = std::fs::symlink_metadata(l.dir.file("other", "x")).unwrap();
        assert!(open_found(&link, &found).is_err());
        assert_eq!(read(&real), "someone's document");
    }

    #[cfg(unix)]
    #[test]
    fn short_leftovers_are_found_only_where_long_names_dont_fit() {
        let l = Left::new("left-short");
        let folder = deep_folder(&l.folder, "/notes.md".len());
        let old = ago(2 * DAY);
        // The name create_temp makes there, and when.
        let (temp, file) = create_temp(&folder.join("notes.md"), true).unwrap();
        drop(file);
        let name = temp.file_name().unwrap().to_str().unwrap();
        assert!(name.len() == 8 && is_short_name(name, SystemTime::now()), "{name}");
        std::fs::remove_file(&temp).unwrap();
        let micros = old.duration_since(UNIX_EPOCH).unwrap().as_micros() as u64;
        let ours = folder.join(short_name(MARK, micros, 8));
        dated(&ours, "my words", old);
        // Other files that could have such a name: written at another time, or too short to tell.
        for (name, t) in [(".profile", old), (".env", old), (short_name(MARK, micros, 7).as_str(), old), (short_name(MARK, micros + 1, 8).as_str(), ago(3 * DAY))] {
            assert!(name == ".profile" || !is_short_name(".profile", old));
            dated(&folder.join(name), "x", t);
        }
        // Whose it is can't be told, so not while any MarkCraft is running.
        assert_eq!(clear_leftovers(&folder, Holds::Documents, &l.drafts, |id| id.is_none()), 0);
        assert!(ours.exists());
        assert_eq!(clear_leftovers(&folder, Holds::Documents, &l.drafts, |_| false), 1);
        assert!(!ours.exists());
        assert_eq!(l.drafts(), ["my words"]);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 4);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_moved_leftover_is_private_even_in_a_shared_drafts_folder() {
        let l = Left::new("left-private");
        tool("/bin/chmod", &["+a", "everyone allow read,file_inherit"], &l.drafts);
        let p = l.leave("my words");
        tool("/bin/chmod", &["+a", "everyone allow read"], &p);
        assert_eq!(l.clear(Holds::Documents), 1);
        for f in std::fs::read_dir(&l.drafts).unwrap().flatten().map(|e| e.path()) {
            assert_eq!((list(&f), mode(&f)), (vec![], 0o600));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_new_document_in_a_folder_without_deleting_leaves_no_copy() {
        // The folder's own rule, its flag, and a rule for the files in it.
        let cases = [("/bin/chmod", "+a", "everyone deny delete_child"), ("/usr/bin/chflags", "uappnd", ""), ("/bin/chmod", "+a", "everyone deny delete,file_inherit")];
        for (cmd, how, rule) in cases {
            let d = Dir::new("add-only");
            let args: Vec<&str> = [how, rule].into_iter().filter(|a| !a.is_empty()).collect();
            tool(cmd, &args, &d.0);
            let p = d.0.join("a.md");
            // Not even a moment's temporary file, which is the final step's.
            let first = write_with(&p, b"new", |_, _| panic!("{rule}: no temporary file"));
            let (text, names) = (std::fs::read_to_string(&p), d.names());
            // Nothing already there is overwritten by it.
            let again = create_new(&p, b"other");
            let second = write(&p, "changed");
            let after = (std::fs::read_to_string(&p), d.names());
            tool("/usr/bin/chflags", &["nouappnd"], &d.0);
            tool("/bin/chmod", &["-R", "-N"], &d.0);
            first.unwrap();
            assert_eq!((text.unwrap().as_str(), names), ("new", vec!["a.md".to_string()]), "{how} {rule}");
            assert_eq!(again.unwrap_err().kind(), ErrorKind::AlreadyExists);
            // Later saves write in place, as before.
            second.unwrap();
            assert_eq!((after.0.unwrap().as_str(), after.1), ("changed", vec!["a.md".to_string()]));
        }
        // Ordinary folders, and rules about something else, still get the careful way.
        let d = Dir::new("add-only-not");
        assert!(!mac::keeps_every_file(&d.0));
        tool("/bin/chmod", &["+a", "everyone deny delete"], &d.0);
        tool("/bin/chmod", &["+a", "everyone allow delete,file_inherit"], &d.0);
        assert!(!mac::keeps_every_file(&d.0));
        tool("/bin/chmod", &["-N"], &d.0);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_hidden_flag_is_kept() {
        use std::os::macos::fs::MetadataExt;
        let flags = |p: &Path| std::fs::metadata(p).unwrap().st_flags();
        let d = Dir::new("flags");
        let p = d.file("a.md", "old");
        for (set, expected) in [("hidden", 0x8000), ("nodump", 0x8001), ("nohidden", 0x1), ("dump", 0)] {
            tool("/usr/bin/chflags", &[set], &p);
            if flags(&p) & 0x8001 != expected {
                return not_tested(&format!("file flags on this disk: {set}"));
            }
            let was = inode(&p);
            write_with(&p, b"new", |temp, target| {
                assert_eq!(flags(temp) & 0x8001, expected);
                replace(temp, target)
            })
            .unwrap();
            // Replaced, not written in place, which would keep them anyway.
            assert_ne!(inode(&p), was);
            assert_eq!(flags(&p) & 0x8001, expected, "{set}");
        }
        // A locked file is still refused, and stays locked and hidden.
        tool("/usr/bin/chflags", &["uchg,hidden"], &p);
        let r = write(&p, "newer");
        let after = flags(&p);
        tool("/usr/bin/chflags", &["nouchg"], &p);
        assert_eq!(r.unwrap_err().kind(), ErrorKind::PermissionDenied);
        assert_eq!((after & 0x8002, read(&p).as_str()), (0x8002, "new"));
        assert_eq!(d.names(), ["a.md"]);
    }

    #[test]
    fn two_windows_clearing_one_folder_lose_nothing() {
        let l = Left::new("left-both");
        for i in 0..40 {
            let t = ago(2 * DAY + i);
            dated(&l.folder.join(name_from(t)), format!("text {i:02}"), t);
        }
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|s| {
            for _ in 0..2 {
                s.spawn(|| {
                    start.wait();
                    l.clear(Holds::Documents)
                });
            }
        });
        // Each text is in Drafts or still where it was. (macOS now and then lets
        // both delete a file, which leaves two copies.)
        let mut texts = l.drafts();
        texts.extend(std::fs::read_dir(&l.folder).unwrap().flatten().map(|e| read(&e.path())));
        texts.sort();
        texts.dedup();
        assert_eq!(texts, (0..40).map(|i| format!("text {i:02}")).collect::<Vec<_>>());
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn an_add_only_folder_is_recognized_through_links_and_rules_from_above() {
        let d = Dir::new("add-only-links");
        let top = d.0.join("top");
        std::fs::create_dir(&top).unwrap();
        tool("/bin/chmod", &["+a", "everyone deny delete,file_inherit,directory_inherit"], &top);
        // The rule comes from the folder above, and the way in is a link.
        let inner = top.join("inner");
        std::fs::create_dir(&inner).unwrap();
        let link = d.0.join("link");
        std::os::unix::fs::symlink(&inner, &link).unwrap();
        let r = write_with(&link.join("a.md"), b"new", |_, _| panic!("no temporary file"));
        // A link to a document that isn't there yet.
        let waiting = d.0.join("b.md");
        std::os::unix::fs::symlink(inner.join("b.md"), &waiting).unwrap();
        let second = write_with(&waiting, b"new", |_, _| panic!("no temporary file"));
        let mut names: Vec<_> = std::fs::read_dir(&inner).unwrap().flatten().map(|e| e.file_name()).collect();
        names.sort();
        tool("/bin/chmod", &["-R", "-N"], &top);
        r.unwrap();
        second.unwrap();
        assert_eq!(names, ["a.md", "b.md"]);
        assert!(std::fs::symlink_metadata(&waiting).unwrap().is_symlink());
    }

    #[test]
    fn text_that_only_looks_like_settings_is_kept() {
        let l = Left::new("left-looks");
        // Another program's JSON in the settings folder, and settings in a document's.
        for (holds, text) in [(Holds::Settings, "{\"a\": 1}"), (Holds::Settings, "my theme=dark"), (Holds::Documents, "theme=dark\n"), (Holds::Documents, "{")] {
            l.leave(text);
            assert_eq!((l.clear(holds), l.count()), (1, 0), "{text}");
        }
        assert_eq!(l.drafts().len(), 4);
    }

    #[cfg(unix)]
    #[test]
    fn a_leftover_whose_copy_doesnt_fit_stays() {
        // In a process of its own that can't write files over a few blocks: like
        // a disk that fills up, the note about the text fits and the text doesn't.
        const CHILD: &str = "MARKCRAFT_TEST_SMALL_FILES";
        let Some(dir) = std::env::var_os(CHILD).map(PathBuf::from) else {
            let l = Left::new("left-full");
            let p = l.leave("my words".repeat(5000));
            let out = std::process::Command::new("/bin/sh")
                .args(["-c", "trap '' XFSZ; ulimit -f 8; exec \"$0\" --exact safe_write::tests::a_leftover_whose_copy_doesnt_fit_stays"])
                .arg(std::env::current_exe().unwrap())
                .env(CHILD, &l.dir.0)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}{}", String::from_utf8_lossy(&out.stderr));
            assert_eq!(read(&p).len(), 40_000);
            assert_eq!(std::fs::read_dir(&l.drafts).unwrap().count(), 0);
            return;
        };
        assert!(std::fs::write(dir.join("too-long"), "my words".repeat(5000)).is_err(), "the limit works");
        assert_eq!(clear_leftovers(&dir.join("docs"), Holds::Documents, &dir.join("drafts"), |_| false), 0);
    }

    #[test]
    fn json_that_isnt_surely_ours_is_kept() {
        let l = Left::new("left-json");
        let texts = [
            "{",
            "th",
            "theme=dark\n",
            "{\n  \"name\": \"my own notes\"\n}",
            "{\n  \"agents\": []\n}",
            "{\n  \"note\": {\n    \"auto_commands\": 1,\n    \"auto_edits\": 1\n  }\n}",
            "{\n  \"active\": true,\n  \"words\": \"mine\"\n}",
            "{\n  \"active\": 0,\n  \"sessions\": [\n    {\n      \"speaker\": \"me\"\n    }\n  ]\n}",
        ];
        for text in texts {
            l.leave(text);
            assert_eq!((l.clear(Holds::Settings), l.count()), (1, 0), "{text}");
        }
        assert_eq!(l.drafts().len(), texts.len());
    }

    #[test]
    fn the_note_about_a_leftover_is_known_as_ours() {
        let l = Left::new("left-note");
        l.leave("my words");
        assert_eq!(l.clear(Holds::Documents), 1);
        let note = std::fs::read_dir(&l.drafts).unwrap().flatten().map(|e| e.path()).find(|p| p.extension().is_some_and(|x| x == "info")).unwrap();
        // As it's written, and once it has been shown.
        for note in [read(&note), format!("{}shown=1800000000\n", read(&note))] {
            let p = l.leave(&note);
            assert_eq!((l.clear(Holds::Drafts), p.exists(), l.drafts().len()), (0, false, 1), "{note}");
            // With anything else in it, it could be a document.
            l.leave(format!("{note}and more\n"));
            assert_eq!(l.clear(Holds::Drafts), 1);
            for f in std::fs::read_dir(&l.drafts).unwrap().flatten().map(|e| e.path()) {
                if f.extension().is_some_and(|x| x == "md") && read(&f) != "my words" {
                    std::fs::remove_file(f.with_extension("info")).unwrap();
                    std::fs::remove_file(f).unwrap();
                }
            }
        }
    }

    #[test]
    fn both_kinds_of_names_are_known_exactly() {
        let t = ago(2 * DAY);
        let nanos = t.duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let (old, new) = (temp_name(12, nanos, 3), session_name(12, nanos, 3, 0xab));
        assert_eq!(new, format!("{MARK}markcraft-12-{nanos:x}-3-00000000000000ab.tmp"));
        let parsed = |n: &str| parse_temp_name(n).map(|(p, t, s)| (p, t.duration_since(UNIX_EPOCH).unwrap().as_nanos(), s));
        assert_eq!((parsed(&old), parsed(&new)), (Some((12, nanos, None)), Some((12, nanos, Some(0xab)))));
        for wrong in ["-ab.tmp", "-0000000000000000ab.tmp", "-00000000000000AB.tmp", "-+0000000000000ab.tmp", "-00000000000000ab-0.tmp", "-.tmp", "-00000000000000ag.tmp"] {
            assert_eq!(parsed(&old.replace(".tmp", wrong)), None, "{wrong}");
        }
        // What's really made, and the longest there can be.
        let d = Dir::new("names");
        let (made, _file) = create_temp(&d.0.join("a.md"), true).unwrap();
        assert_eq!(parse_temp_name(made.file_name().unwrap().to_str().unwrap()).unwrap().2, Some(crate::made_here::session()));
        assert!(session_name(u32::MAX, u64::MAX.into(), u64::MAX, u64::MAX).len() <= 100);
    }

    #[cfg(unix)]
    #[test]
    fn every_length_of_path_can_be_saved_and_is_cleared_safely() {
        let l = Left::new("left-lengths");
        // From where even the longest name fits to where only short ones do.
        for room in [12, 40, 47, 48, 60, 63, 64, 65, 80, 81, 90] {
            let folder = deep_folder(&l.folder.join(room.to_string()), room);
            let p = folder.join("notes.md");
            write(&p, "new file").unwrap();
            write_with(&p, b"changed", |temp, target| {
                let name = temp.file_name().unwrap().to_str().unwrap();
                assert!(parse_temp_name(name).is_some() || is_short_name(name, SystemTime::now()) && only_short_names_fit(&folder), "{room}: {name}");
                replace(temp, target)
            })
            .unwrap();
            assert_eq!((read(&p).as_str(), std::fs::read_dir(&folder).unwrap().count()), ("changed", 1), "{room}");
        }
        // A short name doesn't say who made it, so it stays in a document's folder.
        let folder = deep_folder(&l.folder.join("short"), "/notes.md".len());
        let old = ago(2 * DAY);
        let short = folder.join(short_name(MARK, old.duration_since(UNIX_EPOCH).unwrap().as_micros() as u64, 8));
        dated(&short, "my words", old);
        assert_eq!(clear_made_here(&folder, &l.drafts, |_| false, |_| true), 0);
        assert!(short.exists());
    }

    /// Saves, and crashes just before the document would be replaced.
    pub(crate) fn save_and_crash(p: &Path, text: &str) -> ! {
        let r = write_with(p, text.as_bytes(), |_, _| std::process::abort());
        panic!("no crash: {r:?}")
    }

    /// `Left::clear` with some of its steps replaced.
    fn clear_steps(l: &Left, ours: bool, settle: &dyn Fn(&Path) -> Result<()>, remove: &dyn Fn(&Path) -> Result<()>) -> usize {
        clear_with(&l.folder, Holds::Documents, &l.drafts, |_| false, &Steps { ours: &|_, _| Ok(ours), settle, remove })
    }

    #[test]
    fn a_leftover_that_isnt_surely_ours_stays() {
        let l = Left::new("left-theirs");
        let p = l.leave("a colleague's words");
        let empty = l.leave("");
        assert_eq!(clear_steps(&l, false, &|_| Ok(()), &|_| panic!("deletes it")), 0);
        assert!(p.exists() && empty.exists());
        assert!(l.drafts().is_empty());
    }

    #[test]
    fn the_copy_goes_only_if_the_original_is_surely_there() {
        // Deleted, and an error all the same.
        let l = Left::new("left-error");
        let p = l.leave("my words");
        let deletes = |p: &Path| {
            std::fs::remove_file(p).unwrap();
            Err(Error::from(ErrorKind::TimedOut))
        };
        assert_eq!(clear_steps(&l, true, &|_| Ok(()), &deletes), 1);
        assert_eq!((p.exists(), l.drafts()), (false, vec!["my words".to_string()]));
        // Something else has its name now.
        l.leave("more words");
        let swaps = |p: &Path| {
            std::fs::remove_file(p).unwrap();
            std::fs::write(p, "other text").unwrap();
            Err(Error::from(ErrorKind::TimedOut))
        };
        assert_eq!(clear_steps(&l, true, &|_| Ok(()), &swaps), 1);
        assert_eq!(l.drafts(), ["more words", "my words"]);
        // Not deleted.
        let l = Left::new("left-error-stays");
        let p = l.leave("my words");
        assert_eq!(clear_steps(&l, true, &|_| Ok(()), &|_| Err(ErrorKind::TimedOut.into())), 0);
        assert_eq!((read(&p).as_str(), l.drafts().len()), ("my words", 0));
    }

    /// Clears as one of two that are at it together: with its copy made, each
    /// gives the other a second to get as far, before the original goes.
    fn clear_beside_another(l: &Left, me: usize) -> usize {
        let settle = |d: &Path| {
            std::fs::write(l.dir.0.join(format!("copied-{me}")), "").unwrap();
            let start = std::time::Instant::now();
            while !l.dir.0.join(format!("copied-{}", 1 - me)).exists() && start.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(2));
            }
            sync_folder(d)
        };
        clear_steps(l, true, &settle, &|p| std::fs::remove_file(p))
    }

    #[test]
    fn two_that_clear_together_keep_a_leftover_once() {
        let l = Left::new("left-together");
        let p = l.leave("my words");
        let moved: usize = std::thread::scope(|s| {
            let both = [0, 1].map(|me| {
                let l = &l;
                s.spawn(move || clear_beside_another(l, me))
            });
            both.map(|t| t.join().unwrap()).iter().sum()
        });
        assert_eq!((p.exists(), l.drafts(), moved), (false, vec!["my words".to_string()], 1));
    }

    /// As two windows do, which are programs of their own.
    #[test]
    fn two_windows_that_clear_together_keep_a_leftover_once() {
        const WHERE: &str = "MARKCRAFT_TEST_TOGETHER";
        const ME: &str = "MARKCRAFT_TEST_TOGETHER_ME";
        if let Some(dir) = std::env::var_os(WHERE).map(PathBuf::from) {
            let l = std::mem::ManuallyDrop::new(Left { folder: dir.join("docs"), drafts: dir.join("drafts"), dir: Dir(dir) });
            clear_beside_another(&l, std::env::var(ME).unwrap().parse().unwrap());
            return;
        }
        let l = Left::new("left-windows");
        let p = l.leave("my words");
        let both = ["0", "1"].map(|me| {
            std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", "safe_write::tests::two_windows_that_clear_together_keep_a_leftover_once"])
                .envs([(WHERE, l.dir.0.as_os_str()), (ME, me.as_ref())])
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap()
        });
        for window in both {
            let out = window.wait_with_output().unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
        }
        assert_eq!((p.exists(), l.drafts()), (false, vec!["my words".to_string()]));
    }

    #[test]
    fn drafts_is_on_the_disk_before_the_original_is_deleted() {
        let l = Left::new("left-order");
        let p = l.leave("my words");
        let settled = std::cell::Cell::new(false);
        let settle = |d: &Path| {
            assert_eq!((d, l.drafts().len(), p.exists()), (l.drafts.as_path(), 1, true));
            settled.set(true);
            sync_folder(d)
        };
        let remove = |p: &Path| {
            assert!(settled.get(), "deleted too early");
            std::fs::remove_file(p)
        };
        assert_eq!(clear_steps(&l, true, &settle, &remove), 1);
        // A disk that fails then: the original stays.
        let p = l.leave("more");
        assert_eq!(clear_steps(&l, true, &|_| Err(ErrorKind::Other.into()), &|_| panic!("deletes it")), 0);
        assert_eq!((read(&p).as_str(), l.drafts().len()), ("more", 1));
        assert!(sync_folder(&l.dir.0.join("nowhere")).is_err() || cfg!(windows));
    }

    #[test]
    fn owners_count_only_on_disks_that_keep_them() {
        let d = Dir::new("owners");
        let p = d.file("a", "x");
        assert!(owners_count(&File::open(&p).unwrap(), &p).unwrap(), "the disk with the temporary folder");
        // Not a disk at all, and with files of ours in it (or everyone's).
        #[cfg(target_os = "macos")]
        let other = Path::new("/dev/null");
        #[cfg(target_os = "linux")]
        let other = Path::new("/proc/self/status");
        #[cfg(unix)]
        assert!(!owners_count(&File::open(other).unwrap(), other).unwrap());
        // This computer over its own network, where its administrators may do that.
        #[cfg(windows)]
        {
            let local = p.canonicalize().unwrap().to_string_lossy().replace("\\\\?\\", "");
            let shared = PathBuf::from(format!("\\\\localhost\\{}", local.replacen(':', "$", 1)));
            match File::open(&shared) {
                Ok(f) => assert!(!owners_count(&f, &shared).unwrap_or(false), "{}", shared.display()),
                Err(e) => not_tested(&format!("a network drive on Windows: {e}")),
            }
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_file_made_just_before_a_direct_write_isnt_overwritten() {
        let d = Dir::new("add-only-race");
        tool("/bin/chmod", &["+a", "everyone deny delete_child"], &d.0);
        let p = d.0.join("a.md");
        let r = write_steps(&p, b"new", |p| std::fs::write(p, "someone else's").unwrap(), |_, _| panic!("no temporary file"));
        let text = read(&p);
        tool("/bin/chmod", &["-N"], &d.0);
        assert_eq!((r.unwrap_err().kind(), text.as_str()), (ErrorKind::AlreadyExists, "someone else's"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_hidden_flag_lost_in_the_move_is_set_again() {
        use std::os::macos::fs::MetadataExt;
        let d = Dir::new("flags-moved");
        let p = d.file("a.md", "old");
        tool("/usr/bin/chflags", &["hidden"], &p);
        // As on an ExFAT disk.
        write_with(&p, b"new", |temp, target| {
            replace(temp, target)?;
            tool("/usr/bin/chflags", &["nohidden"], target);
            Ok(())
        })
        .unwrap();
        assert_eq!(std::fs::metadata(&p).unwrap().st_flags() & 0x8000, 0x8000);
    }

    /// Clearing itself, not only the check it uses: on a disk that ignores
    /// owners, mounted inside a trusted folder and reached through a link.
    #[cfg(target_os = "macos")]
    #[test]
    fn leftovers_on_a_disk_without_owners_stay() {
        /// Only this test's own disk, by where it's mounted.
        struct Mounted(PathBuf);
        impl Drop for Mounted {
            fn drop(&mut self) {
                let _ = std::process::Command::new("/usr/bin/hdiutil").args(["detach", "-force"]).arg(&self.0).output();
            }
        }
        let l = Left::new("left-disk");
        let (image, disk) = (l.dir.0.join("disk.dmg"), l.folder.join("disk"));
        std::fs::create_dir(&disk).unwrap();
        let hdiutil = |args: &[&std::ffi::OsStr]| {
            let mut said = String::new();
            // (It's sometimes busy for a moment.)
            for _ in 0..5 {
                let out = std::process::Command::new("/usr/bin/hdiutil").args(args).output().unwrap();
                if out.status.success() {
                    return Ok(());
                }
                said = String::from_utf8_lossy(&out.stderr).to_string();
                std::thread::sleep(Duration::from_millis(300));
            }
            Err(said)
        };
        let made = hdiutil(&["create".as_ref(), "-size".as_ref(), "2m".as_ref(), "-fs".as_ref(), "HFS+".as_ref(), "-volname".as_ref(), "MCTEST".as_ref(), image.as_os_str()]);
        let mounted = Mounted(disk.clone());
        let made = made.and_then(|_| hdiutil(&["attach".as_ref(), "-nobrowse".as_ref(), "-owners".as_ref(), "off".as_ref(), "-mountpoint".as_ref(), disk.as_os_str(), image.as_os_str()]));
        if let Err(e) = made {
            return not_tested(&format!("leftovers on a disk without owners: {e}"));
        }
        let link = l.dir.0.join("link");
        std::os::unix::fs::symlink(&disk, &link).unwrap();
        let (t, name) = (ago(2 * DAY), name_from(ago(2 * DAY)));
        dated(&disk.join(&name), "a colleague's words", t);
        // (And one with a session's number, which is what a document's folder needs.)
        let noted = session_name(4_000_000_001, t.duration_since(UNIX_EPOCH).unwrap().as_nanos(), 8, 7);
        dated(&disk.join(&noted), "more of them", t);
        let cleared = [&disk, &link].map(|d| clear_leftovers(d, Holds::Documents, &l.drafts, |_| false));
        let made_here = [&disk, &link].map(|d| clear_made_here(d, &l.drafts, |_| false, |_| true));
        let text = std::fs::read_to_string(disk.join(&name));
        let more = std::fs::read_to_string(disk.join(&noted));
        drop(mounted);
        assert_eq!((cleared, text.unwrap().as_str(), l.drafts().len()), ([0, 0], "a colleague's words", 0));
        assert_eq!((made_here, more.unwrap().as_str()), ([0, 0], "more of them"));
        // The same file on the computer's own disk is taken.
        dated(&l.folder.join(&name), "my words", t);
        assert_eq!(l.clear(Holds::Documents), 1);
        dated(&l.folder.join(&noted), "my words", t);
        assert_eq!(clear_made_here(&l.folder, &l.drafts, |_| false, |_| true), 1);
    }
}
