//! Moves a file to the system's Trash (the Recycle Bin on Windows). What can't
//! go there stays where it is, with an error that says so. It's never deleted
//! instead, and if the system did that all the same, the error says it's gone.
//!
//! The `trash` crate does this too, but 5.4.2 is its last release: it's no
//! longer maintained.

use std::path::{Path, PathBuf};

/// What this system calls it.
pub const NAME: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

/// Moves a file (or a folder, whole) to the Trash.
pub fn put(path: &Path) -> Result<(), String> {
    check(path, system::put(path))
}

/// `moved` is what the system said about it, with its new place if it told that.
fn check(path: &Path, moved: Result<Option<PathBuf>, String>) -> Result<(), String> {
    let why = match moved {
        Ok(at) if at.as_ref().is_none_or(|at| at.symlink_metadata().is_ok()) => return Ok(()),
        Ok(_) => String::new(),
        Err(why) => why,
    };
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    let why = if why.is_empty() { why } else { format!(" ({why})") };
    let gone = path.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound);
    Err(if gone {
        format!("“{name}” is gone from its folder, but MarkCraft couldn't find it in the {NAME}. If it's still open here, save it to get it back.{why}")
    } else {
        format!("“{name}” couldn't be moved to the {NAME}, so it's still in its folder.{why}")
    })
}

#[cfg(target_os = "macos")]
mod system {
    use objc2::runtime::{AnyObject, Bool};
    use objc2::{class, msg_send};

    pub fn put(path: &std::path::Path) -> Result<Option<std::path::PathBuf>, String> {
        let c = std::ffi::CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
        unsafe {
            let s: *mut AnyObject = msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()];
            let url: *mut AnyObject = msg_send![class!(NSURL), fileURLWithPath: s];
            let fm: *mut AnyObject = msg_send![class!(NSFileManager), defaultManager];
            let mut err: *mut AnyObject = std::ptr::null_mut();
            let ok: Bool = msg_send![fm, trashItemAtURL: url, resultingItemURL: std::ptr::null_mut::<*mut AnyObject>(), error: &mut err];
            if ok.as_bool() { Ok(None) } else { Err(String::new()) }
        }
    }
}

#[cfg(windows)]
mod system {
    use std::path::{Path, PathBuf};
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::*;
    use windows::core::{Error, HSTRING, Result};

    /// Returns where Windows says it is in the Recycle Bin (nowhere, if that's empty).
    pub fn put(path: &Path) -> std::result::Result<Option<PathBuf>, String> {
        // The shell wants backslashes, and git gives forward ones. Windows also
        // drops a dot or space at the end of a name, which is then another file's.
        let full = std::path::absolute(path).map_err(|e| e.to_string())?;
        if full != path {
            return Err("Windows can't use this name".into());
        }
        let moved = unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().map_err(why)?;
            let moved = recycle(&full);
            CoUninitialize();
            moved.map_err(why)?
        };
        // Some of the shell's codes for "nothing was done" count as success.
        if full.symlink_metadata().is_ok() { Err("Windows left it there".into()) } else { Ok(Some(moved)) }
    }

    /// `RecycleItem` gives an error for what it can't recycle: tried on Windows
    /// Server 2025 with the bin turned off, by a policy too, with a file too large
    /// for it, on a network path and on a `subst` drive. Each file stayed.
    /// `IFileOperation` and `SHFileOperation` delete for good what they can't
    /// recycle (on a network drive, say), and don't always ask.
    unsafe fn recycle(full: &Path) -> Result<PathBuf> {
        unsafe {
            let bin: IShellItem = SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
            let item: IShellItem = SHCreateItemFromParsingName(&HSTRING::from(full.as_os_str()), None)?;
            let from: ITransferSource = item.GetParent()?.BindToHandler(None, &BHID_Transfer)?;
            let there = from.RecycleItem(&item, &bin, TSF_NORMAL.0 as u32)?;
            let Ok(name) = there.GetDisplayName(SIGDN_FILESYSPATH) else { return Ok(PathBuf::new()) };
            let at = PathBuf::from(String::from_utf16_lossy(name.as_wide()));
            CoTaskMemFree(Some(name.0 as *const _));
            Ok(at)
        }
    }

    /// Windows has no text for the shell's own codes, or the wrong one.
    fn why(e: Error) -> String {
        match e.code() {
            COPYENGINE_E_RECYCLE_FORCE_NUKE | COPYENGINE_E_RECYCLE_BIN_NOT_FOUND => "this drive has no Recycle Bin, or it's turned off".into(),
            COPYENGINE_E_RECYCLE_SIZE_TOO_BIG => "it's too large for the Recycle Bin".into(),
            COPYENGINE_E_SHARING_VIOLATION_SRC => "another program has it open".into(),
            c if (c.0 as u32 >> 16) & 0x1fff == 0x27 => format!("Windows error {:#010x}", c.0),
            _ => e.message(),
        }
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
mod system {
    pub fn put(path: &std::path::Path) -> Result<Option<std::path::PathBuf>, String> {
        super::freedesktop::put(path, super::freedesktop::home_trash()).map(|_| None).map_err(|e| e.to_string())
    }
}

/// The Trash of Linux desktops (specifications.freedesktop.org/trash-spec):
/// the one in the home folder, or for another drive the one at its top. A file
/// is only ever renamed, never copied to another drive and then deleted.
#[cfg(any(all(unix, not(target_os = "macos")), all(unix, test)))]
#[cfg_attr(target_os = "macos", allow(dead_code))]
mod freedesktop {
    use std::ffi::{OsStr, OsString, c_char, c_int, c_long};
    use std::io::{Error, ErrorKind, Result, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt};
    use std::path::{Path, PathBuf};

    #[repr(C)]
    struct Tm {
        sec: c_int,
        min: c_int,
        hour: c_int,
        mday: c_int,
        mon: c_int,
        year: c_int,
        wday: c_int,
        yday: c_int,
        isdst: c_int,
        gmtoff: c_long,
        zone: *const c_char,
    }

    unsafe extern "C" {
        fn getuid() -> u32;
        fn time(out: *mut c_long) -> c_long;
        fn localtime_r(time: *const c_long, out: *mut Tm) -> *mut Tm;
    }

    pub fn home_trash() -> Option<PathBuf> {
        let set = |name| std::env::var_os(name).map(PathBuf::from).filter(|p| p.is_absolute());
        Some(set("XDG_DATA_HOME").or_else(|| Some(set("HOME")?.join(".local/share")))?.join("Trash"))
    }

    pub fn put(path: &Path, home: Option<PathBuf>) -> Result<()> {
        // Where it really is; a link itself isn't followed.
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { return Err(ErrorKind::InvalidInput.into()) };
        let path = folder.canonicalize()?.join(name);
        let drive = path.symlink_metadata()?.dev();
        if let Some(home) = home {
            let near = home.ancestors().find_map(|p| p.metadata().ok());
            if near.is_some_and(|m| m.dev() == drive) {
                return put_in(&path, &home, None);
            }
        }
        let top = path.ancestors().skip(1).take_while(|p| p.metadata().is_ok_and(|m| m.dev() == drive)).last();
        let top = top.ok_or_else(|| Error::other("its drive has no Trash"))?;
        let me = unsafe { getuid() };
        // One made for everybody must be a real folder with the sticky bit.
        let shared = top.join(".Trash");
        if shared.symlink_metadata().is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0) && put_in(&path, &shared.join(me.to_string()), Some(top)).is_ok() {
            return Ok(());
        }
        put_in(&path, &top.join(format!(".Trash-{me}")), Some(top))
    }

    /// `top` is the top of the drive, when `trash` isn't the home folder's.
    pub fn put_in(path: &Path, trash: &Path, top: Option<&Path>) -> Result<()> {
        if top.is_some() && trash.symlink_metadata().is_ok_and(|m| !m.is_dir() || m.uid() != unsafe { getuid() }) {
            return Err(Error::other("its drive's Trash belongs to someone else"));
        }
        let (files, infos) = (trash.join("files"), trash.join("info"));
        for dir in [&files, &infos] {
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
        }
        let from = top.and_then(|t| path.strip_prefix(t).ok()).unwrap_or(path);
        let note = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", encoded(from.as_os_str()), now());
        let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
        for n in 1..10_000 {
            let mut free: OsString = name.into();
            if n > 1 {
                free.push(format!(".{n}"));
            }
            let mut info = free.clone();
            info.push(".trashinfo");
            let info = infos.join(info);
            // Making this file takes the name.
            let mut file = match std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&info) {
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                made => made?,
            };
            let to = files.join(&free);
            let taken = to.symlink_metadata().is_ok();
            let moved = if taken { Ok(()) } else { file.write_all(note.as_bytes()).and_then(|_| std::fs::rename(path, &to)) };
            if taken || moved.is_err() {
                let _ = std::fs::remove_file(&info);
            }
            if !taken {
                return moved;
            }
        }
        Err(ErrorKind::AlreadyExists.into())
    }

    /// As in a web address, but with its slashes.
    fn encoded(path: &OsStr) -> String {
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"/-_.~".contains(&b);
        path.as_bytes().iter().map(|&b| if plain(b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
    }

    /// The local date and time.
    fn now() -> String {
        unsafe {
            let mut t: Tm = std::mem::zeroed();
            localtime_r(&time(std::ptr::null_mut()), &mut t);
            format!("{:04}-{:02}-{:02}T{:02}:{:02}:{:02}", t.year + 1900, t.mon + 1, t.mday, t.hour, t.min, t.sec)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("markcraft-trash-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.canonicalize().unwrap()
    }

    /// With a Trash of its own.
    #[cfg(unix)]
    #[test]
    fn linux_files_go_to_the_trash_with_a_note_of_their_place() {
        let dir = folder("linux");
        let (file, trash) = (dir.join("a é.md"), dir.join("data/Trash"));
        let read = |p: &str| std::fs::read_to_string(trash.join(p)).unwrap();
        for text in ["one", "two"] {
            std::fs::write(&file, text).unwrap();
            freedesktop::put(&file, Some(trash.clone())).unwrap();
            assert!(!file.exists());
        }
        assert_eq!((read("files/a é.md"), read("files/a é.md.2")), ("one".into(), "two".into()));
        let note = read("info/a é.md.2.trashinfo");
        let place = dir.join("a%20%C3%A9.md");
        let date = note.strip_prefix(&format!("[Trash Info]\nPath={}\nDeletionDate=", place.display())).expect(&note);
        assert!(date.starts_with("20") && date.len() == "2026-12-29T10:00:00\n".len(), "{note}");

        // Another drive's: the place is counted from its top.
        std::fs::write(&file, "three").unwrap();
        freedesktop::put_in(&file, &dir.join(".Trash-me"), Some(&dir)).unwrap();
        let note = std::fs::read_to_string(dir.join(".Trash-me/info/a é.md.trashinfo")).unwrap();
        assert!(note.contains("\nPath=a%20%C3%A9.md\n"), "{note}");

        // No Trash can be made there, or it's a link to somewhere else.
        std::fs::write(&file, "four").unwrap();
        std::fs::write(dir.join("in the way"), "").unwrap();
        std::os::unix::fs::symlink(&trash, dir.join("link")).unwrap();
        assert!(freedesktop::put(&file, Some(dir.join("in the way/Trash"))).is_err());
        assert!(freedesktop::put_in(&file, &dir.join("link"), Some(&dir)).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "four");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_isnt_in_the_trash_is_told_apart_from_one_that_stayed() {
        let dir = folder("told");
        let (file, bin) = (dir.join("a.md"), dir.join("$R1.md"));
        std::fs::write(&file, "").unwrap();
        let stays = check(&file, Err("no bin".into())).unwrap_err();
        assert!(stays.contains("so it's still in its folder. (no bin)"), "{stays}");
        std::fs::rename(&file, &bin).unwrap();
        assert_eq!((check(&file, Ok(Some(bin.clone()))), check(&file, Ok(None))), (Ok(()), Ok(())));
        for (moved, why) in [(Ok(Some(dir.join("$R2.md"))), ""), (Ok(Some(PathBuf::new())), ""), (Err("no such file".into()), "(no such file)")] {
            let gone = check(&file, moved).unwrap_err();
            assert!(gone.contains("“a.md” is gone from its folder") && !gone.contains("still in its folder") && gone.ends_with(why), "{gone}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The Recycle Bin and its settings are the person's own, so the tests with
    /// them run only on GitHub's computers, and one at a time.
    #[cfg(windows)]
    static BIN: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// Takes its file out again.
    #[cfg(windows)]
    #[test]
    fn windows_files_go_to_the_recycle_bin() {
        let _one = BIN.lock().unwrap_or_else(|e| e.into_inner());
        let dir = folder("windows");
        let dir = Path::new(dir.to_str().unwrap().trim_start_matches(r"\\?\"));
        // Windows would take this name for the other file's.
        std::fs::write(dir.join("kept.md"), "kept").unwrap();
        assert!(put(&dir.join("kept.md.")).is_err());
        assert_eq!(std::fs::read_to_string(dir.join("kept.md")).unwrap(), "kept");
        if std::env::var_os("GITHUB_ACTIONS").is_some() {
            let file = dir.join("new é.md");
            std::fs::write(&file, "new").unwrap();
            // The way git's paths look.
            let at = system::put(Path::new(&file.to_str().unwrap().replace('\\', "/"))).unwrap().unwrap();
            assert!(!file.exists());
            assert_eq!(std::fs::read_to_string(&at).unwrap(), "new", "{at:?}");
            std::fs::remove_file(&at).unwrap();
            let _ = std::fs::remove_file(at.with_file_name(at.file_name().unwrap().to_str().unwrap().replacen("$R", "$I", 1)));
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[cfg(windows)]
    fn output(program: &str, args: &[&str]) -> Option<String> {
        let out = std::process::Command::new(program).args(args).output().unwrap();
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }

    /// A number in the registry, changed until this is dropped.
    #[cfg(windows)]
    struct Setting {
        key: String,
        name: &'static str,
        /// As it was, or none.
        was: Option<String>,
        /// The key was made for it.
        made: bool,
    }

    #[cfg(windows)]
    impl Setting {
        fn new(key: String, name: &'static str) -> Self {
            let was = output("reg", &["query", &key, "/v", name]).map(|s| s.split_whitespace().last().unwrap().to_string());
            let made = output("reg", &["query", &key]).is_none();
            let set = Setting { key, name, was, made };
            set.to("1");
            set
        }

        fn to(&self, value: &str) {
            output("reg", &["add", &self.key, "/v", self.name, "/t", "REG_DWORD", "/d", value, "/f"]).unwrap();
        }
    }

    #[cfg(windows)]
    impl Drop for Setting {
        fn drop(&mut self) {
            match &self.was {
                Some(was) => self.to(was),
                None if self.made => drop(output("reg", &["delete", &self.key, "/f"])),
                None => drop(output("reg", &["delete", &self.key, "/v", self.name, "/f"])),
            }
        }
    }

    /// Moves a file to the Recycle Bin for the test below, in a process of its
    /// own: Windows reads the bin's settings only once in each.
    #[cfg(windows)]
    #[test]
    fn put_for_another_test() {
        if let Some(file) = std::env::var_os("MARKCRAFT_TEST_TRASH") {
            println!("said: {:?}", put(Path::new(&file)));
        }
    }

    /// Where Windows can't recycle, Explorer deletes for good. This doesn't.
    #[cfg(windows)]
    #[test]
    fn windows_files_that_cant_go_to_the_recycle_bin_stay() {
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let _one = BIN.lock().unwrap_or_else(|e| e.into_inner());
        let dir = folder("no-bin");
        let dir = dir.to_str().unwrap().trim_start_matches(r"\\?\");
        let stays = |what: &str, file: &Path| {
            std::fs::write(file, "new").unwrap();
            let exe = std::env::current_exe().unwrap();
            let args = ["--exact", "trash::tests::put_for_another_test", "--nocapture"];
            let out = std::process::Command::new(exe).args(args).env("MARKCRAFT_TEST_TRASH", file).output().unwrap();
            let out = String::from_utf8_lossy(&out.stdout);
            println!("{what}: {out}");
            assert!(out.contains("so it's still in its folder. (this drive has no Recycle Bin"), "{what}: {out}");
            assert_eq!(std::fs::read_to_string(file).unwrap(), "new", "{what}");
        };
        let user = r"HKCU\Software\Microsoft\Windows\CurrentVersion";
        let volume = output("mountvol", &[&dir[..3], "/L"]).unwrap();
        let volume = &volume[volume.find('{').unwrap()..=volume.find('}').unwrap()];
        for (key, name) in [(format!(r"{user}\Explorer\BitBucket\Volume\{volume}"), "NukeOnDelete"), (format!(r"{user}\Policies\Explorer"), "NoRecycleFiles")] {
            let set = Setting::new(key.clone(), name);
            stays(name, &Path::new(dir).join("off.md"));
            let was = set.was.clone();
            drop(set);
            let now = output("reg", &["query", &key, "/v", name]).map(|s| s.split_whitespace().last().unwrap().to_string());
            assert_eq!(now, was, "{name} is back as it was");
        }
        stays("network", Path::new(&format!(r"\\localhost\{}$\{}\net.md", &dir[..1], &dir[3..])));
        let _ = std::fs::remove_dir_all(dir);
    }
}
