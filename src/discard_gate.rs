//! Keeps assistants from writing files whose changes are discarded, and from
//! writing back afterwards what they read before that.
//!
//! Most of what an assistant changes goes through the window's thread, which
//! knows what's being discarded. But a connection writes files other than its
//! document on its own thread (`fs/write_text_file`). Both ask here.
//!
//! What a program writes to a file by itself can't be kept from it. That's
//! looked for afterwards: see `Discard::written_again`.

use crate::{Place, ToDiscard, Touched, real_place};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// What an assistant is told whose change is refused.
pub(crate) const DISCARDING: &str = "The person is discarding this file's changes right now, so nothing was changed. Read it again when that's done.";
const DISCARDED: &str = "The person discarded this file's changes meanwhile, so nothing was changed. Read it again first.";
const STOPPED: &str = "The person stopped this, so nothing was changed.";

/// One for the window and all its connections.
#[derive(Default)]
pub(crate) struct Gate(Mutex<State>);

#[derive(Default)]
struct State {
    /// The discard under way.
    now: Option<ToDiscard>,
    /// Goes up when a discard begins or ends.
    count: u64,
    /// The files discarded so far, and the count then.
    past: Vec<(Touched, u64)>,
    /// What connections are writing at this moment.
    writing: Vec<PathBuf>,
}

impl Gate {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// From now on nothing is written to these files. False (and nothing
    /// happens) if one of them is being written at this moment.
    pub(crate) fn begin(&self, what: &ToDiscard) -> bool {
        let mut s = self.state();
        if s.writing.iter().any(|p| what.file_at(p).is_some()) {
            return false;
        }
        s.count += 1;
        s.now = Some(what.clone());
        true
    }

    /// The discard is over. `done`: the changes that were discarded.
    pub(crate) fn end(&self, done: &[PathBuf]) {
        let mut s = self.state();
        s.count += 1;
        let (what, count) = (s.now.take(), s.count);
        for f in what.into_iter().flat_map(|w| w.files).filter(|f| done.contains(&f.change)) {
            s.past.retain(|(p, _)| p.place != f.place);
            s.past.push((f, count));
        }
    }

    pub(crate) fn writing(&self) -> Vec<PathBuf> {
        self.state().writing.clone()
    }

    fn count(&self) -> u64 {
        self.state().count
    }
}

/// What one connection knows of the files it reads and writes itself.
#[derive(Default)]
pub(crate) struct Known {
    gate: Arc<Gate>,
    /// The gate's count when the connection began.
    began: u64,
    /// The gate's count when it last read a file, or the person last agreed to
    /// a change there.
    at: HashMap<PathBuf, u64>,
}

impl Known {
    pub(crate) fn new(gate: Arc<Gate>) -> Known {
        Known { began: gate.count(), gate, at: HashMap::new() }
    }

    pub(crate) fn now(&self) -> u64 {
        self.gate.count()
    }

    /// It has the file's text as of `at` (see [`Known::now`]), or the person
    /// agreed to its change then. `at` is taken before reading or asking: a
    /// discard may begin meanwhile.
    pub(crate) fn knows(&mut self, path: &Path, at: u64) {
        self.at.insert(real_place(path), at);
    }

    /// Whether the file's changes were discarded since the assistant read it:
    /// what it wants to write may have them.
    pub(crate) fn outdated(&self, path: &Path) -> bool {
        let at = self.at.get(&real_place(path)).copied().unwrap_or(self.began);
        self.gate.state().discarded_after(path, at)
    }

    /// Asked right before writing. The file isn't discarded before the result
    /// is dropped. Otherwise why it can't be written.
    pub(crate) fn write(&self, path: &Path, stopped: &AtomicBool) -> Result<Writing, String> {
        let at = self.at.get(&real_place(path)).copied().unwrap_or(self.began);
        let mut s = self.gate.state();
        if stopped.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        if s.now.as_ref().is_some_and(|w| w.file_at(path).is_some()) {
            return Err(DISCARDING.into());
        }
        if s.discarded_after(path, at) {
            return Err(DISCARDED.into());
        }
        s.writing.push(path.into());
        Ok(Writing(Arc::clone(&self.gate), path.into()))
    }

    /// The same, before the person is asked: nobody is about what can't be.
    pub(crate) fn refused(&self, path: &Path, stopped: &AtomicBool) -> Option<String> {
        if stopped.load(Ordering::Relaxed) {
            return Some(STOPPED.into());
        }
        self.gate.state().now.as_ref().is_some_and(|w| w.file_at(path).is_some()).then(|| DISCARDING.into())
    }
}

impl State {
    fn discarded_after(&self, path: &Path, at: u64) -> bool {
        let place = Place::of(path);
        self.past.iter().any(|(f, count)| *count > at && f.is(&place))
    }
}

pub(crate) struct Writing(Arc<Gate>, PathBuf);

impl Drop for Writing {
    fn drop(&mut self) {
        let mut s = self.0.state();
        if let Some(k) = s.writing.iter().position(|p| *p == self.1) {
            s.writing.swap_remove(k);
        }
    }
}
