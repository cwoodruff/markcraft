//! Which temporary files this computer's MarkCraft made. In a folder that's
//! synced (Dropbox and the like), a colleague's or one's other computer's look
//! just like our own, and clearing one away here deletes it for everyone.
//!
//! Each run of MarkCraft (a session) has a random number, which is in the names
//! of its temporary files (see safe_write.rs). It's noted in the Sessions
//! folder beside the settings. A match by chance is out of the question, unlike
//! with times and process ids. A note is one small file, named after the
//! session's number, with a hash of that number and this computer's id:
//! settings can be synced or copied to another computer too, whose sessions
//! these aren't. The id itself is never written down.
//!
//! Whenever something is missing, damaged or can't be read, the answer is "not
//! made here", and the file stays where it is.

use std::io::{Result, Write};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::SystemTime;

/// How many sessions are remembered; what older ones left stays where it is.
const KEPT: usize = 1000;

/// This session's number.
pub fn session() -> u64 {
    static N: OnceLock<u64> = OnceLock::new();
    // The standard library's hash tables get their keys from the system's random numbers.
    *N.get_or_init(|| std::hash::BuildHasher::hash_one(&std::hash::RandomState::new(), std::process::id()))
}

/// Notes this session, once. It's on the disk's list before this returns, so
/// before anything is saved; only waiting for the disk and clearing out old
/// notes happen in the background. Without a note nothing else changes.
pub fn note_session(dir: &Path) {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let Some(file) = computer().and_then(|id| note(dir, session(), id).ok()) else { return };
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let _ = file.sync_all();
            forget_old(&dir, KEPT);
        });
    });
}

/// Whether the session with this number ran on this computer.
pub fn is_ours(dir: &Path, session: u64) -> bool {
    computer().is_some_and(|id| is_from(dir, session, id))
}

fn path_of(dir: &Path, session: u64) -> PathBuf {
    dir.join(format!("{session:016x}"))
}

fn is_from(dir: &Path, session: u64, computer: &[u8]) -> bool {
    std::fs::read(path_of(dir, session)).is_ok_and(|b| b == contents(session, computer).as_bytes())
}

/// Writes a session's note.
fn note(dir: &Path, session: u64, computer: &[u8]) -> Result<std::fs::File> {
    std::fs::create_dir_all(dir)?;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let mut file = options.open(path_of(dir, session))?;
    file.write_all(contents(session, computer).as_bytes())?;
    Ok(file)
}

/// One line: SHA-256 of the session's number (so that notes don't show which
/// are from the same computer) and the computer's id.
fn contents(session: u64, computer: &[u8]) -> String {
    let hash = sha256(&[b"MarkCraft session", &session.to_be_bytes()[..], computer].concat());
    hash.iter().map(|b| format!("{b:02x}")).chain(["\n".to_string()]).collect()
}

/// Removes all but the newest notes.
fn forget_old(dir: &Path, keep: usize) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    let mut notes: Vec<(SystemTime, PathBuf)> = list
        .flatten()
        .filter(|e| e.file_name().to_str().is_some_and(|n| u64::from_str_radix(n, 16).is_ok_and(|s| format!("{s:016x}") == n && s != session())))
        .filter_map(|e| Some((e.metadata().ok().filter(|m| m.is_file())?.modified().ok()?, e.path())))
        .collect();
    notes.sort_by(|a, b| b.cmp(a));
    // (This session's own isn't in the list.)
    for (_, p) in notes.iter().skip(keep.saturating_sub(1)) {
        let _ = std::fs::remove_file(p);
    }
}

/// This computer's own id, if it has one that can be read.
fn computer() -> Option<&'static [u8]> {
    static ID: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    ID.get_or_init(read_computer).as_deref()
}

/// The Mac's hardware UUID.
#[cfg(target_os = "macos")]
fn read_computer() -> Option<Vec<u8>> {
    #[repr(C)]
    struct Wait {
        seconds: i64,
        nanoseconds: i64,
    }
    unsafe extern "C" {
        fn gethostuuid(id: *mut u8, wait: *const Wait) -> i32;
    }
    let mut id = [0u8; 16];
    // SAFETY: the id is 16 bytes long, and both pointers are valid during the call.
    let r = unsafe { gethostuuid(id.as_mut_ptr(), &Wait { seconds: 1, nanoseconds: 0 }) };
    (r == 0 && id != [0; 16]).then(|| id.to_vec())
}

/// Made when Linux was installed.
#[cfg(target_os = "linux")]
fn read_computer() -> Option<Vec<u8>> {
    let id = ["/etc/machine-id", "/var/lib/dbus/machine-id"].iter().find_map(|p| std::fs::read_to_string(p).ok())?;
    let id = id.trim();
    (id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) && id.bytes().any(|b| b != b'0')).then(|| id.as_bytes().to_vec())
}

/// Made when Windows was installed.
#[cfg(windows)]
fn read_computer() -> Option<Vec<u8>> {
    use std::ffi::c_void;
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegGetValueW(key: isize, path: *const u16, name: *const u16, flags: u32, kind: *mut u32, value: *mut c_void, size: *mut u32) -> u32;
    }
    // HKEY_LOCAL_MACHINE, which is a negative 32-bit number.
    const MACHINE: isize = 0x8000_0002_u32 as i32 as isize;
    // RRF_RT_REG_SZ and RRF_SUBKEY_WOW6464KEY.
    const FLAGS: u32 = 0x2 | 0x1_0000;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (path, name) = (wide("SOFTWARE\\Microsoft\\Cryptography"), wide("MachineGuid"));
    let mut value = [0u16; 64];
    let mut size = size_of_val(&value) as u32;
    // SAFETY: both names end with a zero, and the call writes at most `size` bytes to the value.
    let r = unsafe { RegGetValueW(MACHINE, path.as_ptr(), name.as_ptr(), FLAGS, std::ptr::null_mut(), value.as_mut_ptr().cast(), &mut size) };
    let id = String::from_utf16_lossy(&value).trim_end_matches('\0').to_string();
    // "xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx"
    (r == 0 && id.len() == 36 && id.bytes().any(|b| b != b'0' && b != b'-')).then(|| id.into_bytes())
}

#[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
fn read_computer() -> Option<Vec<u8>> {
    None
}

/// SHA-256 (FIPS 180-4). Rust's library has no hash that can't be turned back.
fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
        0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
        0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
        0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3, 0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
    ];
    let mut h: [u32; 8] = [0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19];
    // A one bit, zeros, and the length in bits fill up the last block of 64 bytes.
    let mut all = data.to_vec();
    all.push(0x80);
    all.resize((data.len() + 9).next_multiple_of(64) - 8, 0);
    all.extend((data.len() as u64 * 8).to_be_bytes());
    for block in all.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (w, b) in w.iter_mut().zip(block.chunks_exact(4)) {
            *w = u32::from_be_bytes([b[0], b[1], b[2], b[3]]);
        }
        for i in 16..64 {
            let (a, b) = (w[i - 15], w[i - 2]);
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w[i] = w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1);
        }
        let mut v = h;
        for i in 0..64 {
            let [a, b, c, d, e, f, g, last] = v;
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let t1 = last.wrapping_add(s1).wrapping_add((e & f) ^ (!e & g)).wrapping_add(K[i]).wrapping_add(w[i]);
            let t2 = s0.wrapping_add((a & b) ^ (a & c) ^ (b & c));
            v = [t1.wrapping_add(t2), a, b, c, d.wrapping_add(t1), e, f, g];
        }
        for (h, v) in h.iter_mut().zip(v) {
            *h = h.wrapping_add(v);
        }
    }
    let mut out = [0; 32];
    for (o, h) in out.chunks_exact_mut(4).zip(h) {
        o.copy_from_slice(&h.to_be_bytes());
    }
    out
}

/// Notes a session of this computer, or of another one. Never in the person's
/// own settings: only in a temporary folder.
#[cfg(test)]
pub(crate) fn note_for_test(dir: &Path, session: u64, here: bool) {
    assert!(dir.starts_with(std::env::temp_dir()), "{}", dir.display());
    let id = computer().expect("this computer's id");
    note(dir, session, if here { id } else { b"another computer" }).unwrap();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("markcraft-made-here-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    #[test]
    fn hashes_like_everyone_else() {
        let hex = |s: &[u8]| sha256(s).iter().map(|b| format!("{b:02x}")).collect::<String>();
        // The standard's own examples: nothing, one block, and two.
        assert_eq!(hex(b""), "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855");
        assert_eq!(hex(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        assert_eq!(hex(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"), "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1");
        assert_eq!(hex(&[b'a'; 1_000_000]), "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0");
    }

    #[test]
    fn a_session_is_known_only_by_an_intact_note_of_this_computer() {
        let d = folder("notes");
        let id = computer().expect("this computer has an id");
        assert!(!is_ours(&d, 5), "no folder yet");
        note(&d, 5, id).unwrap();
        assert!(is_ours(&d, 5) && !is_ours(&d, 6));
        let p = path_of(&d, 5);
        let whole = std::fs::read(&p).unwrap();
        // The id isn't in it, and another session's note doesn't look alike.
        assert_eq!(whole.len(), 65);
        let hex: String = id.iter().map(|b| format!("{b:02x}")).collect();
        let text = String::from_utf8(whole.clone()).unwrap();
        assert!(!text.contains(&hex) && !text.contains(&*String::from_utf8_lossy(id)));
        assert_ne!(contents(6, id), text);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&p).unwrap().permissions()) & 0o777, 0o600);
        // Cut off anywhere, changed, longer, under another number, or missing.
        for n in 0..whole.len() {
            std::fs::write(&p, &whole[..n]).unwrap();
            assert!(!is_ours(&d, 5), "{n}");
        }
        for other in [[&b"0"[..], &whole[1..]].concat(), [&whole[..], b"x"].concat(), vec![0; 65], text.to_uppercase().into_bytes()] {
            if other != whole {
                std::fs::write(&p, other).unwrap();
                assert!(!is_ours(&d, 5));
            }
        }
        std::fs::write(path_of(&d, 6), &whole).unwrap();
        assert!(!is_ours(&d, 6));
        std::fs::write(&p, &whole).unwrap();
        assert!(is_ours(&d, 5) && !is_from(&d, 5, b"another computer"));
        std::fs::remove_file(&p).unwrap();
        assert!(!is_ours(&d, 5));
        // Another computer's, in settings that are synced.
        note(&d, 7, b"another computer").unwrap();
        assert!(!is_ours(&d, 7));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn windows_note_their_sessions_at_once_and_old_ones_go() {
        let d = folder("many");
        let id = computer().unwrap();
        std::thread::scope(|s| {
            for w in 0..4u64 {
                let d = &d;
                s.spawn(move || {
                    for n in 0..30 {
                        note(d, w * 1000 + n, id).unwrap();
                        forget_old(d, 1000);
                    }
                });
            }
        });
        assert!((0..4).all(|w| (0..30).all(|n| is_ours(&d, w * 1000 + n))));
        // The newest are kept, and so are this session's note and other files.
        let long_ago = SystemTime::now() - std::time::Duration::from_secs(86_400);
        note(&d, session(), id).unwrap().set_modified(long_ago - std::time::Duration::from_secs(9)).unwrap();
        for n in 0..30 {
            std::fs::OpenOptions::new().write(true).open(path_of(&d, n)).unwrap().set_modified(long_ago).unwrap();
        }
        std::fs::write(d.join("notes.txt"), "x").unwrap();
        forget_old(&d, 91);
        assert!((0..30).all(|n| !is_ours(&d, n)));
        assert!((1..4).all(|w| (0..30).all(|n| is_ours(&d, w * 1000 + n))));
        assert!(is_ours(&d, session()) && d.join("notes.txt").exists());
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 92);
        let _ = std::fs::remove_dir_all(&d);
    }
}
