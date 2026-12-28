//! One MarkCraft at a time: a file opened from File Explorer (Windows) or a
//! file manager (Linux) while MarkCraft is running opens as a new tab in that
//! window, instead of starting a second copy. (On the Mac, Finder already
//! sends files to the running app; see macos_open.rs.)
//!
//! The first copy listens on a fixed port of this computer only (127.0.0.1).
//! A later copy started with files sends their paths there and quits. Nothing
//! is reachable from other computers, and a copy that can't reach the first
//! one simply runs on its own.

use eframe::egui;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::Duration;

/// The port the running copy listens on (loopback only).
const PORT: u16 = 47_917;
/// The first line of a request, and the reply that confirms it was MarkCraft.
const HELLO: &str = "MARKCRAFT-OPEN 1";
const OK: &str = "MARKCRAFT-OK";

fn addr() -> SocketAddr {
    SocketAddr::from((Ipv4Addr::LOCALHOST, PORT))
}

/// Sends `files` to a running MarkCraft. True when it took them.
pub fn forward(files: &[PathBuf]) -> bool {
    let Ok(mut s) = TcpStream::connect_timeout(&addr(), Duration::from_millis(300)) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
    let mut msg = format!("{HELLO}\n");
    for f in files {
        // Relative paths are made whole here: the running copy has another working folder.
        let full = std::path::absolute(f).unwrap_or_else(|_| f.clone());
        msg += &format!("{}\n", full.display());
    }
    msg.push('\n');
    if s.write_all(msg.as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    let _ = s.take(64).read_to_string(&mut reply);
    reply.trim() == OK
}

/// Becomes the copy that later ones send their files to: the paths arrive
/// on the returned channel (each wakes the window). None when another program
/// has the port.
pub fn listen(ctx_slot: std::sync::Arc<std::sync::OnceLock<egui::Context>>) -> Option<Receiver<PathBuf>> {
    let listener = TcpListener::bind(addr()).ok()?;
    let (tx, rx) = channel();
    std::thread::Builder::new().name("markcraft-open".into()).spawn(move || serve(listener, tx, ctx_slot)).ok()?;
    Some(rx)
}

fn serve(listener: TcpListener, tx: Sender<PathBuf>, ctx: std::sync::Arc<std::sync::OnceLock<egui::Context>>) {
    for stream in listener.incoming().flatten() {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut lines = BufReader::new(stream.try_clone().expect("socket")).lines();
        if lines.next().and_then(Result::ok).as_deref() != Some(HELLO) {
            continue; // not MarkCraft: ignore it
        }
        let mut got = 0;
        for line in lines.by_ref() {
            let Ok(l) = line else { break };
            if l.is_empty() {
                break;
            }
            let p = PathBuf::from(l);
            if p.is_absolute() && tx.send(p).is_ok() {
                got += 1;
            }
        }
        let mut s = stream;
        let _ = s.write_all(format!("{OK}\n").as_bytes());
        if got > 0 {
            if let Some(c) = ctx.get() {
                c.request_repaint();
            }
        }
    }
}

/// At start-up: hand `files` to a MarkCraft that's already running (true:
/// this copy should quit), or become the one others hand theirs to. Several
/// files opened at once from File Explorer start several copies together, so
/// a copy that finds the port taken but gets no answer tries again briefly.
pub fn start(files: &[PathBuf], ctx_slot: std::sync::Arc<std::sync::OnceLock<egui::Context>>) -> (bool, Option<Receiver<PathBuf>>) {
    for _ in 0..10 {
        if !files.is_empty() && forward(files) {
            return (true, None);
        }
        if let Some(rx) = listen(ctx_slot.clone()) {
            return (false, Some(rx));
        }
        if files.is_empty() {
            break; // started without files: just run
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    (false, None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// For a test that can't run here. That's a failure on the build server
    /// (which sets CI), and elsewhere a note that the test runner doesn't hide.
    fn not_tested(why: &str) {
        assert!(std::env::var_os("CI").is_none(), "NOT TESTED: {why}");
        let _ = writeln!(std::io::stderr(), "\nNOT TESTED: {why}");
    }

    #[test]
    fn a_second_copy_hands_its_files_to_the_first() {
        // Another test run (or MarkCraft itself) may hold the port: then there's nothing to check.
        let slot = std::sync::Arc::new(std::sync::OnceLock::new());
        let Some(rx) = listen(slot) else {
            return not_tested(&format!("handing files to a running MarkCraft: couldn't listen on port {PORT}"));
        };
        // Full paths on every system ("/tmp/one.md" has no drive letter, so Windows would add one).
        let dir = std::env::temp_dir();
        let files = vec![dir.join("one.md"), dir.join("two words.md")];
        assert!(forward(&files));
        let got: Vec<PathBuf> = (0..2).map(|_| rx.recv_timeout(Duration::from_secs(2)).unwrap()).collect();
        assert_eq!(got, files);
        // Something that isn't MarkCraft is ignored.
        let mut s = TcpStream::connect(addr()).unwrap();
        s.write_all(b"GET / HTTP/1.0\r\n\r\n").unwrap();
        drop(s);
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
    }
}
