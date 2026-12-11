//! Spell checking for the editor.
//!
//! On macOS this uses the system spell checker (NSSpellChecker), so it follows the user's
//! language settings and shares the system "Learn Spelling" dictionary with every other app.
//! On Windows and Linux everything compiles to a stub: `available()` is false and
//! checks return nothing.
//!
//! The Markdown scanner (what counts as prose) is plain Rust and works on every platform.
//!
//! Threading: NSSpellChecker is an AppKit object and Apple does not document it as thread
//! safe (the header says nothing, and AppKit is main-thread-only unless stated otherwise).
//! So `Checker` never touches it off the main thread: it cuts the document into small
//! chunks and checks a few of them per frame within a time budget, on the thread that calls
//! `update` (the UI thread). Every call into AppKit is also serialised by one global lock
//! and wrapped in an autorelease pool, so the free functions are safe to call from any
//! thread (the unit tests do).

// Nothing calls this module until the editor is wired to it.
#![allow(dead_code)]

use eframe::egui;
use std::time::{Duration, Instant};

// ---------------------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------------------

/// True when a system spell checker is present (macOS). False on other platforms, where
/// every other function in this module does nothing.
pub fn available() -> bool {
    backend::available()
}

/// Misspelled words in `text` as char ranges `(start, end)` (end exclusive), counted in
/// chars, not bytes. Uses the user's language settings. Skips what isn't prose in
/// Markdown: fenced and indented code, inline `code`, URLs and e-mail addresses, link
/// targets and image sources, HTML tags and comments, math ($...$ and $$ blocks), YAML
/// front matter at the top, footnote labels, entities, @mentions and #tags, and words that
/// contain digits (or an underscore inside, like snake_case).
/// This checks the whole text in one go; the editor should use `Checker` instead.
pub fn check(text: &str) -> Vec<(usize, usize)> {
    if !available() {
        return Vec::new();
    }
    let masked = mask_markdown(text);
    let mut out = Vec::new();
    for c in chunks(&masked) {
        out.extend(backend::check_chunk(&c));
    }
    out
}

/// Up to 6 spelling suggestions for `word`, best first. Empty when there are none.
pub fn suggestions(word: &str) -> Vec<String> {
    backend::suggestions(word)
}

/// Add `word` to the user's dictionary (the system one, shared with other apps).
pub fn learn(word: &str) {
    backend::learn(word);
}

/// Remove a word the user learned earlier.
pub fn unlearn(word: &str) {
    backend::unlearn(word);
}

/// Ignore `word` for the rest of this run of the app (not saved).
pub fn ignore(word: &str) {
    backend::ignore(word);
}

/// A spell checker the editor drives from its frame loop.
///
/// Call `update(ctx, text)` every frame with the current document text. About half a
/// second after the text stops changing it re-checks, a little per frame (see the module
/// comment on threading), asking egui for repaints until done. `ranges()` is always safe
/// to draw: while the user types, old ranges are shifted to follow the edit, and ranges
/// touching the edit are dropped until the next check finishes.
#[derive(Default)]
pub struct Checker {
    /// The text the ranges below belong to.
    seen: String,
    seen_chars: usize,
    /// Latest misspellings: (start, end, the word itself).
    found: Vec<(usize, usize, String)>,
    /// The same ranges without the words, for `ranges()`.
    plain: Vec<(usize, usize)>,
    /// A re-check is wanted.
    dirty: bool,
    /// When the text last changed (None: check right away).
    changed_at: Option<Instant>,
    /// A check in progress: chunks still to do, and what they found so far.
    todo: Option<std::collections::VecDeque<Chunk>>,
    partial: Vec<(usize, usize)>,
}

/// How long the text must stay unchanged before a re-check starts.
const QUIET: Duration = Duration::from_millis(500);
/// How much AppKit time one frame may spend on checking.
const FRAME_BUDGET: Duration = Duration::from_millis(4);

impl Checker {
    /// Call every frame with the current text.
    pub fn update(&mut self, ctx: &egui::Context, text: &str) {
        if !available() {
            return;
        }
        if text != self.seen {
            self.text_changed(text);
            self.dirty = true;
            self.changed_at = Some(Instant::now());
            self.todo = None;
            self.partial.clear();
        }
        if self.dirty {
            let wait = self.changed_at.map_or(Duration::ZERO, |t| QUIET.saturating_sub(t.elapsed()));
            if !wait.is_zero() {
                ctx.request_repaint_after(wait);
                return;
            }
            self.dirty = false;
            self.partial.clear();
            self.todo = Some(chunks(&mask_markdown(&self.seen)).into());
        }
        if let Some(queue) = &mut self.todo {
            let start = Instant::now();
            while let Some(c) = queue.pop_front() {
                self.partial.extend(backend::check_chunk(&c));
                if start.elapsed() >= FRAME_BUDGET {
                    break;
                }
            }
            if queue.is_empty() {
                self.todo = None;
                let chars: Vec<char> = self.seen.chars().collect();
                self.found = std::mem::take(&mut self.partial)
                    .into_iter()
                    .filter(|&(s, e)| e <= chars.len() && s < e)
                    .map(|(s, e)| (s, e, chars[s..e].iter().collect()))
                    .collect();
                self.plain = self.found.iter().map(|&(s, e, _)| (s, e)).collect();
            } else {
                ctx.request_repaint();
            }
        }
    }

    /// The latest misspelled ranges (char indices, end exclusive), in text order.
    pub fn ranges(&self) -> &[(usize, usize)] {
        &self.plain
    }

    /// Force a re-check right away (after `learn`, `unlearn` or `ignore`).
    pub fn refresh(&mut self) {
        self.dirty = true;
        self.changed_at = None;
        self.todo = None;
        self.partial.clear();
    }

    /// The misspelled range under char index `char_index` (the caret or a click; the
    /// position just after the last letter counts too), with the word. None when the word
    /// there is not (or no longer) the one that was flagged.
    pub fn word_at(&self, text: &str, char_index: usize) -> Option<(usize, usize, String)> {
        let &(s, e, ref w) = self.found.iter().find(|&&(s, e, _)| s <= char_index && char_index <= e)?;
        let now: String = text.chars().skip(s).take(e - s).collect();
        (now == *w).then(|| (s, e, now))
    }

    /// Move the old ranges to follow the edit that turned `self.seen` into `text`.
    fn text_changed(&mut self, text: &str) {
        let old: Vec<char> = self.seen.chars().collect();
        let new: Vec<char> = text.chars().collect();
        let prefix = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
        let max_suffix = old.len().min(new.len()) - prefix;
        let suffix = old.iter().rev().zip(new.iter().rev()).take(max_suffix).take_while(|(a, b)| a == b).count();
        let old_edit_end = old.len() - suffix;
        let delta = new.len() as isize - old.len() as isize;
        self.found = std::mem::take(&mut self.found)
            .into_iter()
            .filter_map(|(s, e, w)| {
                if e < prefix {
                    Some((s, e, w))
                } else if s > old_edit_end {
                    Some(((s as isize + delta) as usize, (e as isize + delta) as usize, w))
                } else {
                    None
                }
            })
            .collect();
        self.plain = self.found.iter().map(|&(s, e, _)| (s, e)).collect();
        self.seen = text.to_owned();
        self.seen_chars = new.len();
    }
}

// ---------------------------------------------------------------------------------------
// Markdown: which parts of the text are prose
// ---------------------------------------------------------------------------------------

/// A piece of the masked document handed to the spell checker.
struct Chunk {
    /// Char index of the chunk's first char in the whole document.
    base: usize,
    text: String,
}

/// Cut the masked text into pieces of roughly 1,000 chars (at line ends, or at any space
/// once a piece reaches 3,000), dropping pieces with no letters.
fn chunks(masked: &[char]) -> Vec<Chunk> {
    let mut out = Vec::new();
    let mut start = 0;
    for i in 0..masked.len() {
        let len = i + 1 - start;
        let cut = i + 1 == masked.len()
            || (masked[i] == '\n' && len >= 1000)
            || (masked[i].is_whitespace() && len >= 3000);
        if cut {
            let piece = &masked[start..=i];
            if piece.iter().any(|c| c.is_alphabetic()) {
                out.push(Chunk { base: start, text: piece.iter().collect() });
            }
            start = i + 1;
        }
    }
    out
}

/// The document with every non-prose char replaced by a space (newlines are kept), so
/// the result has exactly as many chars as `text`, at the same positions.
fn mask_markdown(text: &str) -> Vec<char> {
    let src: Vec<char> = text.chars().collect();
    let mut m = Masker { src: &src, out: src.clone() };
    // A NUL would end the string early when it is passed to AppKit.
    for c in m.out.iter_mut() {
        if *c == '\0' {
            *c = ' ';
        }
    }

    // Lines as [start, end) without the newline.
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut s = 0;
    for (i, &c) in src.iter().enumerate() {
        if c == '\n' {
            lines.push((s, i));
            s = i + 1;
        }
    }
    lines.push((s, src.len()));

    let line_str = |&(a, b): &(usize, usize)| -> String { src[a..b].iter().collect::<String>().trim_end().to_string() };

    // YAML front matter.
    let mut first = 0;
    if let Some(l0) = lines.first() {
        if line_str(l0).trim_start_matches('\u{feff}') == "---" {
            if let Some(j) = (1..lines.len()).find(|&j| matches!(line_str(&lines[j]).as_str(), "---" | "...")) {
                m.mask(0, lines[j].1);
                first = j + 1;
            }
        }
    }

    let mut fence: Option<(char, usize)> = None;
    let mut in_math = false;
    let mut in_comment = false;
    let mut in_list = false;
    let mut prev_blank = true;
    let mut prev_code = false;

    for &(a, b) in &lines[first..] {
        let line = &src[a..b];
        let lead = line.iter().take_while(|c| **c == ' ' || **c == '\t').count();
        let indent: usize = line[..lead].iter().map(|&c| if c == '\t' { 4 } else { 1 }).sum();
        let t = &line[lead..];
        let blank = t.iter().all(|c| c.is_whitespace());

        // Inside a fenced code block: everything is code until the closing fence.
        if let Some((fc, fl)) = fence {
            m.mask(a, b);
            let run = t.iter().take_while(|&&c| c == fc).count();
            if run >= fl && t[run..].iter().all(|c| c.is_whitespace()) {
                fence = None;
            }
            prev_blank = false;
            prev_code = true;
            continue;
        }
        if in_math {
            m.mask(a, b);
            if t.windows(2).any(|w| w == ['$', '$']) {
                in_math = false;
            }
            prev_blank = false;
            prev_code = false;
            continue;
        }
        if blank {
            prev_blank = true;
            continue;
        }

        // Opening fence.
        if let Some(&fc) = t.first().filter(|&&c| c == '`' || c == '~') {
            let run = t.iter().take_while(|&&c| c == fc).count();
            if run >= 3 && !(fc == '`' && t[run..].contains(&'`')) {
                fence = Some((fc, run));
                m.mask(a, b);
                prev_blank = false;
                prev_code = true;
                continue;
            }
        }
        // Display math opened with $$ and not closed on the same line.
        if t.starts_with(&['$', '$']) && !t[2..].windows(2).any(|w| w == ['$', '$']) {
            in_math = true;
            m.mask(a, b);
            prev_blank = false;
            prev_code = false;
            continue;
        }

        let is_item = is_list_item(t);
        if is_item && indent < 4 {
            in_list = true;
        } else if indent == 0 && prev_blank {
            in_list = false;
        }
        // Indented code: 4+ columns after a blank line or other code, outside of lists.
        if indent >= 4 && !in_list && (prev_blank || prev_code) {
            m.mask(a, b);
            prev_blank = false;
            prev_code = true;
            continue;
        }
        prev_blank = false;
        prev_code = false;

        // Link reference definition: `[id]: target "title"`.
        if indent < 4 && t.first() == Some(&'[') {
            if let Some(k) = t.windows(2).position(|w| w == [']', ':']) {
                m.mask(a + lead + k + 2, b);
                continue;
            }
        }
        m.inline(a, b, &mut in_comment);
    }
    m.out
}

fn is_list_item(t: &[char]) -> bool {
    match t.first() {
        Some('-' | '*' | '+') => matches!(t.get(1), None | Some(' ' | '\t')),
        Some(c) if c.is_ascii_digit() => {
            let n = t.iter().take_while(|c| c.is_ascii_digit()).count();
            n <= 9 && matches!(t.get(n), Some('.' | ')')) && matches!(t.get(n + 1), None | Some(' ' | '\t'))
        }
        _ => false,
    }
}

struct Masker<'a> {
    src: &'a [char],
    out: Vec<char>,
}

impl Masker<'_> {
    /// Blank out [a, b) (newlines stay).
    fn mask(&mut self, a: usize, b: usize) {
        for c in &mut self.out[a..b.min(self.src.len())] {
            if *c != '\n' {
                *c = ' ';
            }
        }
    }

    fn starts_with(&self, i: usize, pat: &str) -> bool {
        pat.chars().enumerate().all(|(k, p)| self.src.get(i + k) == Some(&p))
    }

    /// Position of the first `pat` at or after `from` and before `end`.
    fn find(&self, from: usize, end: usize, pat: &str) -> Option<usize> {
        (from..end).find(|&i| self.starts_with(i, pat))
    }

    /// Mask the non-prose parts of one text line [a, b).
    fn inline(&mut self, a: usize, b: usize, in_comment: &mut bool) {
        let src = self.src;
        let mut i = a;
        if *in_comment {
            match self.find(a, b, "-->") {
                Some(k) => {
                    self.mask(a, k + 3);
                    i = k + 3;
                    *in_comment = false;
                }
                None => {
                    self.mask(a, b);
                    return;
                }
            }
        }
        while i < b {
            let c = src[i];
            match c {
                '\\' => i += 2,
                '`' => {
                    let n = src[i..b].iter().take_while(|&&c| c == '`').count();
                    // The closing run must be exactly as long as the opening one.
                    let mut j = i + n;
                    let mut close = None;
                    while j < b {
                        if src[j] == '`' {
                            let m = src[j..b].iter().take_while(|&&c| c == '`').count();
                            if m == n {
                                close = Some(j + m);
                                break;
                            }
                            j += m;
                        } else {
                            j += 1;
                        }
                    }
                    match close {
                        Some(end) => {
                            self.mask(i, end);
                            i = end;
                        }
                        None => i += n,
                    }
                }
                '$' => i = self.math(i, b),
                '<' => i = self.angle(i, b, in_comment),
                ']' if src.get(i + 1) == Some(&'(') => {
                    // Link or image target: keep the text, drop `(...)`.
                    let mut depth = 0;
                    let mut end = None;
                    for (j, &ch) in src.iter().enumerate().take(b).skip(i + 1) {
                        match ch {
                            '(' => depth += 1,
                            ')' => {
                                depth -= 1;
                                if depth == 0 {
                                    end = Some(j + 1);
                                    break;
                                }
                            }
                            _ => {}
                        }
                    }
                    match end {
                        Some(e) => {
                            self.mask(i + 1, e);
                            i = e;
                        }
                        None => i += 1,
                    }
                }
                ']' if src.get(i + 1) == Some(&'[') => match (i + 2..b).find(|&j| src[j] == ']') {
                    Some(e) => {
                        self.mask(i + 1, e + 1);
                        i = e + 1;
                    }
                    None => i += 1,
                },
                '[' if src.get(i + 1) == Some(&'^') => match (i + 2..b).find(|&j| src[j] == ']') {
                    Some(e) => {
                        self.mask(i, e + 1);
                        i = e + 1;
                    }
                    None => i += 1,
                },
                '&' => {
                    let n = src[i + 1..b].iter().take(10).take_while(|c| c.is_ascii_alphanumeric() || **c == '#').count();
                    if n > 0 && src.get(i + 1 + n) == Some(&';') {
                        self.mask(i, i + n + 2);
                        i += n + 2;
                    } else {
                        i += 1;
                    }
                }
                c if c.is_alphanumeric() && (i == a || !(src[i - 1].is_alphanumeric())) => i = self.word(i, a, b),
                _ => i += 1,
            }
        }
    }

    /// `$...$` and `$$...$$` on one line. Returns where to continue.
    fn math(&mut self, i: usize, b: usize) -> usize {
        let src = self.src;
        if src.get(i + 1) == Some(&'$') {
            return match self.find(i + 2, b, "$$") {
                Some(k) => {
                    self.mask(i, k + 2);
                    k + 2
                }
                None => i + 2,
            };
        }
        // Pandoc's rule keeps "costs $5 and $10" out: the opener isn't followed by a
        // space, the closer isn't preceded by one or followed by a digit.
        if !src.get(i + 1).is_some_and(|c| !c.is_whitespace() && i + 1 < b) {
            return i + 1;
        }
        let mut j = i + 1;
        while j < b {
            if src[j] == '\\' {
                j += 2;
                continue;
            }
            if src[j] == '$' && !src[j - 1].is_whitespace() && !src.get(j + 1).is_some_and(|c| c.is_ascii_digit() && j + 1 < b) {
                self.mask(i, j + 1);
                return j + 1;
            }
            j += 1;
        }
        i + 1
    }

    /// `<...>`: HTML tags, comments, autolinks. Returns where to continue.
    fn angle(&mut self, i: usize, b: usize, in_comment: &mut bool) -> usize {
        let src = self.src;
        if self.starts_with(i, "<!--") {
            return match self.find(i + 4, b, "-->") {
                Some(k) => {
                    self.mask(i, k + 3);
                    k + 3
                }
                None => {
                    self.mask(i, b);
                    *in_comment = true;
                    b
                }
            };
        }
        let Some(&d) = src.get(i + 1).filter(|_| i + 1 < b) else {
            return i + 1;
        };
        if !(d.is_alphabetic() || d == '/' || d == '!' || d == '?') {
            return i + 1;
        }
        let Some(j) = (i + 1..b).find(|&j| src[j] == '>') else {
            return i + 1;
        };
        let inner = &src[i + 1..j];
        let name_start = usize::from(d == '/');
        let name_len = inner[name_start.min(inner.len())..].iter().take_while(|c| c.is_alphanumeric() || **c == '-').count();
        let after = inner.get(name_start + name_len);
        let tag_like = d == '!' || d == '?' || (name_len > 0 && after.is_none_or(|c| c.is_whitespace() || *c == '/'));
        let autolink = !inner.iter().any(|c| c.is_whitespace()) && inner.iter().any(|&c| c == ':' || c == '@');
        if tag_like || autolink {
            self.mask(i, j + 1);
            j + 1
        } else {
            i + 1
        }
    }

    /// Handle a word starting at `i` (line starts at `a`, ends at `b`): bare URLs,
    /// e-mail addresses, words with digits. Returns where to continue.
    fn word(&mut self, i: usize, a: usize, b: usize) -> usize {
        let src = self.src;
        // URLs.
        for scheme in ["http://", "https://", "ftp://", "file://", "mailto:", "www."] {
            if self.starts_with(i, scheme) {
                let end = (i..b).find(|&j| src[j].is_whitespace() || matches!(src[j], '<' | '>' | '"')).unwrap_or(b);
                self.mask(i, end);
                return end;
            }
        }
        // E-mail addresses.
        let ext = src[i..b].iter().take_while(|c| c.is_alphanumeric() || matches!(**c, '.' | '_' | '%' | '+' | '-' | '@' | '\'')).count();
        if let Some(at) = src[i..i + ext].iter().position(|&c| c == '@') {
            if at > 0 && at + 1 < ext && src[i + at + 1..i + ext].contains(&'.') {
                self.mask(i, i + ext);
                return i + ext;
            }
        }
        // A word: letters and digits, with _ - ' joining parts.
        let n = src[i..b].iter().take_while(|c| c.is_alphanumeric() || matches!(**c, '_' | '-' | '\'' | '\u{2019}')).count();
        let w = &src[i..i + n];
        let has_digit = w.iter().any(|c| c.is_numeric());
        let inner_underscore = w.windows(3).any(|t| t[1] == '_' && t[0].is_alphanumeric() && t[2].is_alphanumeric());
        let tagged = i > a && matches!(src[i - 1], '@' | '#');
        if has_digit || inner_underscore || tagged {
            self.mask(i, i + n);
        }
        i + n
    }
}

// ---------------------------------------------------------------------------------------
// Backends
// ---------------------------------------------------------------------------------------

#[cfg(target_os = "macos")]
mod backend {
    use super::Chunk;
    use objc2::encode::{Encode, Encoding};
    use objc2::rc::autoreleasepool;
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2::{class, msg_send};
    use std::ffi::{CStr, CString};
    use std::os::raw::c_char;
    use std::sync::{Mutex, OnceLock};

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct NSRange {
        location: usize,
        length: usize,
    }

    unsafe impl Encode for NSRange {
        const ENCODING: Encoding = Encoding::Struct("_NSRange", &[usize::ENCODING, usize::ENCODING]);
    }

    /// All AppKit spell checker calls go through this lock, one at a time.
    static LOCK: Mutex<()> = Mutex::new(());
    /// Our own "document" for ignored words.
    static TAG: OnceLock<isize> = OnceLock::new();

    fn ns_string(s: &str) -> *mut AnyObject {
        let c = CString::new(s.replace('\0', " ")).unwrap_or_default();
        unsafe { msg_send![class!(NSString), stringWithUTF8String: c.as_ptr()] }
    }

    fn rust_string(s: *mut AnyObject) -> Option<String> {
        if s.is_null() {
            return None;
        }
        unsafe {
            let p: *const c_char = msg_send![s, UTF8String];
            (!p.is_null()).then(|| CStr::from_ptr(p).to_string_lossy().into_owned())
        }
    }

    /// NSSpellChecker's class, loading AppKit first if the process hasn't (it normally has).
    fn spell_class() -> Option<&'static AnyClass> {
        if let Some(c) = AnyClass::get(c"NSSpellChecker") {
            return Some(c);
        }
        autoreleasepool(|_| unsafe {
            let bundle: *mut AnyObject =
                msg_send![class!(NSBundle), bundleWithPath: ns_string("/System/Library/Frameworks/AppKit.framework")];
            if !bundle.is_null() {
                let _: Bool = msg_send![bundle, load];
            }
        });
        AnyClass::get(c"NSSpellChecker")
    }

    /// Run `f` with the shared checker and our document tag, under the lock and a pool.
    fn with_checker<R>(f: impl FnOnce(*mut AnyObject, isize) -> R) -> Option<R> {
        let cls = spell_class()?;
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Some(autoreleasepool(|_| unsafe {
            let sc: *mut AnyObject = msg_send![cls, sharedSpellChecker];
            if sc.is_null() {
                return None;
            }
            let tag = *TAG.get_or_init(|| msg_send![cls, uniqueSpellDocumentTag]);
            Some(f(sc, tag))
        }))
        .flatten()
    }

    pub fn available() -> bool {
        with_checker(|_, _| ()).is_some()
    }

    /// NSTextCheckingTypeSpelling.
    const TYPE_SPELLING: u64 = 1 << 1;
    /// NSTextCheckingTypeSpelling as the `resultType` of a result.
    const RESULT_SPELLING: u64 = 2;

    /// Misspellings in one chunk, as char ranges in the whole document.
    ///
    /// This uses the unified `checkString:range:types:...` call, not the older
    /// `checkSpellingOfString:...`: the old one with no language checks against all of the
    /// user's spelling languages at once (a word is fine if any language has it), which
    /// misses real mistakes when "Automatic by Language" is on. The unified call detects
    /// the language of the text like a text view does.
    pub fn check_chunk(chunk: &Chunk) -> Vec<(usize, usize)> {
        let text = &chunk.text;
        with_checker(|sc, tag| unsafe {
            let s = ns_string(text);
            let len: usize = msg_send![s, length];
            let arr: *mut AnyObject = msg_send![sc,
                checkString: s,
                range: NSRange { location: 0, length: len },
                types: TYPE_SPELLING,
                options: std::ptr::null_mut::<AnyObject>(),
                inSpellDocumentWithTag: tag,
                orthography: std::ptr::null_mut::<*mut AnyObject>(),
                wordCount: std::ptr::null_mut::<isize>()];
            let mut units: Vec<(usize, usize)> = Vec::new();
            if !arr.is_null() {
                let n: usize = msg_send![arr, count];
                for i in 0..n {
                    let r: *mut AnyObject = msg_send![arr, objectAtIndex: i];
                    let rg: NSRange = msg_send![r, range];
                    // The call also reports the detected language (type 1); keep spelling (2).
                    let kind: u64 = msg_send![r, resultType];
                    if kind == RESULT_SPELLING && rg.length > 0 && rg.location <= len && rg.location + rg.length <= len {
                        units.push((rg.location, rg.location + rg.length));
                    }
                }
            }
            units.sort_unstable();
            // Convert UTF-16 offsets to char offsets in one pass over the text.
            let mut it = text.chars().map(|c| c.len_utf16());
            let (mut char_pos, mut unit_pos) = (0usize, 0usize);
            let mut to_char = |target: usize| -> usize {
                while unit_pos < target {
                    match it.next() {
                        Some(u) => {
                            unit_pos += u;
                            char_pos += 1;
                        }
                        None => break,
                    }
                }
                char_pos
            };
            let mut out = Vec::new();
            for (a, b) in units {
                let (start, end) = (to_char(a), to_char(b));
                out.push((chunk.base + start, chunk.base + end));
            }
            out
        })
        .unwrap_or_default()
    }

    pub fn suggestions(word: &str) -> Vec<String> {
        if word.trim().is_empty() {
            return Vec::new();
        }
        with_checker(|sc, tag| unsafe {
            let w = ns_string(word);
            let len: usize = msg_send![w, length];
            let arr: *mut AnyObject = msg_send![sc,
                guessesForWordRange: NSRange { location: 0, length: len },
                inString: w,
                language: std::ptr::null_mut::<AnyObject>(),
                inSpellDocumentWithTag: tag];
            let mut out: Vec<String> = Vec::new();
            if !arr.is_null() {
                let n: usize = msg_send![arr, count];
                for i in 0..n {
                    let item: *mut AnyObject = msg_send![arr, objectAtIndex: i];
                    if let Some(s) = rust_string(item) {
                        if s != word && !out.contains(&s) {
                            out.push(s);
                        }
                        if out.len() == 6 {
                            break;
                        }
                    }
                }
            }
            out
        })
        .unwrap_or_default()
    }

    pub fn learn(word: &str) {
        with_checker(|sc, _| unsafe {
            let _: () = msg_send![sc, learnWord: ns_string(word)];
        });
    }

    pub fn unlearn(word: &str) {
        with_checker(|sc, _| unsafe {
            let _: () = msg_send![sc, unlearnWord: ns_string(word)];
        });
    }

    pub fn ignore(word: &str) {
        with_checker(|sc, tag| unsafe {
            let _: () = msg_send![sc, ignoreWord: ns_string(word), inSpellDocumentWithTag: tag];
        });
    }
}

#[cfg(not(target_os = "macos"))]
mod backend {
    use super::Chunk;

    pub fn available() -> bool {
        false
    }
    pub fn check_chunk(_: &Chunk) -> Vec<(usize, usize)> {
        Vec::new()
    }
    pub fn suggestions(_: &str) -> Vec<String> {
        Vec::new()
    }
    pub fn learn(_: &str) {}
    pub fn unlearn(_: &str) {}
    pub fn ignore(_: &str) {}
}

// ---------------------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        let chars: Vec<char> = text.chars().collect();
        check(text).into_iter().map(|(s, e)| chars[s..e].iter().collect()).collect()
    }

    fn masked(text: &str) -> String {
        mask_markdown(text).into_iter().collect()
    }

    // The scanner is plain Rust and is tested on every platform.

    #[test]
    fn mask_keeps_length_and_prose() {
        let t = "Hello `code` world https://a.b/c and me@x.org $x+y$ <b>bold</b> [t](http://u) ![alt](p.png) v2 snake_case";
        let m = masked(t);
        assert_eq!(m.chars().count(), t.chars().count());
        let left: Vec<&str> = m.split_whitespace().collect();
        assert_eq!(left, ["Hello", "world", "and", "bold", "[t]", "![alt]"]);
    }

    #[test]
    fn mask_blocks() {
        let t = "---\ntitle: Tehh\n---\nProse\n\n```rust\nlet fooo = 1;\n```\n\n    indented cod\n\n$$\nxx + yy\n$$\n\nEnd <!-- hid\nden --> done\n";
        let left: Vec<String> = masked(t).split_whitespace().map(String::from).collect();
        assert_eq!(left, ["Prose", "End", "done"]);
    }

    #[test]
    fn list_continuation_is_prose() {
        let t = "- item\n\n    still item text\n\n1. one\n    nested two\n";
        let left: Vec<String> = masked(t).split_whitespace().map(String::from).collect();
        assert_eq!(left, ["-", "item", "still", "item", "text", ".", "one", "nested", "two"]);
    }

    #[test]
    fn currency_is_not_math() {
        // "$5 and $10" must not be taken for math: "and" stays visible.
        let left: Vec<String> = masked("costs $5 and $10 total").split_whitespace().map(String::from).collect();
        assert_eq!(left, ["costs", "$", "and", "$", "total"]);
    }

    #[test]
    fn follows_edits() {
        let mut c = Checker::default();
        c.found = vec![(0, 3, "abc".into()), (10, 13, "xyz".into())];
        c.seen = "abc 123456 xyz".into();
        c.text_changed("abc 12 3456 xyz");
        assert_eq!(c.found, vec![(0, 3, "abc".to_string()), (11, 14, "xyz".to_string())]);
        c.text_changed("abcd 12 3456 xyz");
        assert_eq!(c.found, vec![(12, 15, "xyz".to_string())]);
    }

    #[cfg(target_os = "macos")]
    mod mac {
        use super::*;

        #[test]
        fn flags_only_the_misspelling() {
            assert!(available());
            assert_eq!(words("This sentense has a mistake"), ["sentense"]);
        }

        #[test]
        fn skips_non_prose() {
            let t = "Good `fooo` text.

```
baar bazz
```

See https://exampel.com/qwxz and mail xyzzq@exampel.com, $qqwx$ ok.

$$
zzqx
$$

[label](http://exampel.com/qwxz) ![alt](qwxz.png) <span class=\"qwxz\">hi</span> v2qwx\n";
            // Control: the same kind of nonsense outside code is flagged.
            assert_eq!(words("Plain qwxz here"), ["qwxz"]);
            assert_eq!(words(t), Vec::<String>::new());
            assert_eq!(words("---\ntitle: Tehh\ntags: qwxz\n---\nBody is fine.\n"), Vec::<String>::new());
            assert_eq!(words("---\ntitle: x\n---\nBody tehh.\n"), ["tehh"]);
        }

        #[test]
        fn ranges_are_chars() {
            let t = "The Caf\u{e9} and the na\u{ef}ve baker said teh bread \u{1F600} was good, but this sentense is wrong.";
            let r = check(t);
            let chars: Vec<char> = t.chars().collect();
            let found: Vec<String> = r.iter().map(|&(s, e)| chars[s..e].iter().collect()).collect();
            assert_eq!(found, ["teh", "sentense"]);
            // "teh" starts after 34 chars, even though the emoji and accents take extra bytes.
            assert_eq!(r[0], (34, 37));
        }

        #[test]
        fn suggests() {
            let s = suggestions("sentense");
            assert!(s.contains(&"sentence".to_string()), "{s:?}");
            assert!(s.len() <= 6);
        }

        #[test]
        fn ignore_and_learn() {
            let w = "zqxvblorp";
            assert_eq!(words(&format!("a {w} b")), [w]);
            ignore(w);
            assert!(words(&format!("a {w} b")).is_empty());
            let w2 = "qvxzblarg";
            assert_eq!(words(&format!("a {w2} b")), [w2]);
            learn(w2);
            assert!(words(&format!("a {w2} b")).is_empty());
            unlearn(w2);
            assert_eq!(words(&format!("a {w2} b")), [w2]);
        }

        #[test]
        fn word_at_and_timing() {
            let mut c = Checker::default();
            let t = "The quick brown fox jumpd over";
            c.found = check(t).into_iter().map(|(s, e)| (s, e, t.chars().skip(s).take(e - s).collect())).collect();
            assert_eq!(c.word_at(t, 22).map(|x| x.2), Some("jumpd".to_string()));
            assert_eq!(c.word_at(t, 3), None);
            assert_eq!(c.word_at("The quick brown fox jumped over", 22), None);

            // About 5,000 words of Markdown with a mistake every 50 words.
            let para = "The quick brown fox jumps over the lazy dog while `code_here` and https://example.com/x stay put, \
                        and sentense errors show up now and then in this paragraph of ordinary prose about nothing. \
                        Another line follows with some more words to read and check carefully today.\n\n";
            let mut doc = String::new();
            while doc.split_whitespace().count() < 5000 {
                doc.push_str(para);
            }
            let n_words = doc.split_whitespace().count();
            let t0 = std::time::Instant::now();
            let masked = mask_markdown(&doc);
            let t_mask = t0.elapsed();
            let cs = chunks(&masked);
            let mut worst = std::time::Duration::ZERO;
            let mut found = 0;
            let t1 = std::time::Instant::now();
            for ch in &cs {
                let t = std::time::Instant::now();
                found += backend::check_chunk(ch).len();
                worst = worst.max(t.elapsed());
            }
            println!(
                "TIMING: {n_words} words, {} chars: mask {:?}, spell {:?} in {} chunks (slowest chunk {:?}), {found} flagged; check() total {:?}",
                doc.chars().count(), t_mask, t1.elapsed(), cs.len(), worst, { let t = std::time::Instant::now(); let _ = check(&doc); t.elapsed() }
            );
            assert!(found > 0);
        }
    }
}
