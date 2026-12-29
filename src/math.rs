//! TeX math ($...$ inline, $$...$$ blocks) drawn as pictures, with no browser.
//!
//! The typesetting is MathJax 4 with its SVG output and New Computer Modern
//! font, the same as Typora, running in the QuickJS JavaScript engine on one
//! background thread ("mathjax", in memory of its own: math_memory.rs). The engine and the font's glyph files are
//! inside the program (vendor/mathjax, see vendor/mathjax/build to rebuild
//! them); nothing is fetched at run time. MathJax draws glyphs as paths, so
//! no fonts are needed (except for characters its font lacks, like Chinese
//! in \text{}, which use the computer's fonts). The SVG is turned into
//! pixels with the resvg that merman already uses.
//!
//! The first equation takes a moment (about 0.05 s) while MathJax starts;
//! after that most take 0.3 to 5 milliseconds. MathJax uses about 25 MB of
//! memory once started. Every function here can be called from any thread:
//! the equations queue up for the one "mathjax" thread, and are drawn on
//! threads with room for deep nesting.

use eframe::egui;
use resvg::{tiny_skia, usvg};
use crate::math_memory::{Allocator, Memory};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::mem::ManuallyDrop;
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock, mpsc};

/// Pixels per point the pictures are drawn at, so they stay sharp on Retina screens.
pub const SCALE: f32 = 2.0;

/// Space above a $$ block, in ems of the body text (Typora: `margin: .8em 0 0 0`).
pub const DISPLAY_MARGIN_TOP: f32 = 0.8;

/// MathJax sizes its SVG in `ex` of the text around it, so math is as tall
/// as the body font's x-height says. The body font is Arial (x-height 0.519
/// em) and MathJax's font has an x-height of 0.442 em, so one em of math is
/// 1.17 ems of text.
const MATH_EM: f32 = (1062.0 / 2048.0) / 0.442;

/// Blank pixels around each picture, so slanted letters that reach past
/// MathJax's box aren't cut off.
const PAD: u32 = 2;

/// The biggest picture drawn, in pixels per side.
const MAX_PX: f32 = 8192.0;

const TOO_BIG: &str = "The equation is too big to draw.";
const FAILED: &str = "The equation couldn't be drawn.";

/// A rendered equation as RGBA pixels drawn at SCALE (2.0) pixels per point,
/// with PAD blank pixels (1 point) on every side.
pub struct Picture {
    /// Size in pixels.
    pub px: [usize; 2],
    /// Not premultiplied, like `egui::ColorImage::from_rgba_unmultiplied` wants.
    pub rgba: Vec<u8>,
    /// Points from the picture's bottom edge up to the text baseline (for
    /// lining inline math up with text).
    pub depth: f32,
}

impl Picture {
    /// Size in points.
    pub fn size(&self) -> [f32; 2] {
        [self.px[0] as f32 / SCALE, self.px[1] as f32 / SCALE]
    }
}

/// Renders TeX (without the $ delimiters). `display` = a $$ block (centered
/// display style) vs inline $..$. `size` = the body font size in points (16.0
/// by default; Typora renders math at the text's font size). `color` = text
/// colour (math must follow the theme), on a transparent background.
/// Bad TeX (an unknown command, a missing brace) is an Err with MathJax's message.
pub fn render(tex: &str, display: bool, size: f32, color: [u8; 3]) -> Result<Picture, String> {
    draw(&mathjax(tex, display)?, size, color)
}

/// SVG text for HTML export: sized in `ex` (so it follows the page's font
/// size) and drawn in `currentColor` (so it follows the text colour), the
/// way MathJax puts it in Typora's pages.
pub fn svg(tex: &str, display: bool) -> Result<String, String> {
    mathjax(tex, display)
}

/// A PNG of the equation, black on transparent at SCALE pixels per point,
/// for PDF and Word export. (`render` gives the depth below the baseline.)
pub fn png_bytes(tex: &str, display: bool, size: f32) -> Result<Vec<u8>, String> {
    let p = render(tex, display, size, [0, 0, 0])?;
    let img = image::RgbaImage::from_raw(p.px[0] as u32, p.px[1] as u32, p.rgba).ok_or("The equation couldn't be drawn.")?;
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(out.into_inner())
}

/// Splits a run of text into plain text and inline math, for PDF and Word
/// export: `(true, tex)` for each `$tex$`, `(false, text)` for the rest.
/// Typora's (and Pandoc's) rules: the opening `$` isn't followed by a space,
/// the closing `$` isn't preceded by a space or followed by a digit (so
/// "$5 and $10" is plain text), `\$` is a dollar sign (its backslash is
/// dropped in the plain text), and `$$` is never inline math.
///
/// Note docmodel doesn't turn on pulldown-cmark's math today, so by the time
/// text reaches it Markdown has already removed backslashes (`\$` arrives as
/// `$`, and TeX's `\\` as `\`). Splitting the raw Markdown, or turning on
/// `Options::ENABLE_MATH` there, avoids that.
pub fn split_inline(text: &str) -> Vec<(bool, String)> {
    let b = text.as_bytes();
    let mut out: Vec<(bool, String)> = Vec::new();
    let mut plain = String::new();
    let (mut i, mut from) = (0, 0);
    while i < b.len() {
        match b[i] {
            b'\\' if b.get(i + 1) == Some(&b'$') => {
                plain.push_str(&text[from..i]);
                plain.push('$');
                i += 2;
                from = i;
            }
            // Any other escaped ASCII character stays as it is.
            b'\\' => i += if b.get(i + 1).is_some_and(u8::is_ascii) { 2 } else { 1 },
            b'$' if b.get(i + 1) == Some(&b'$') => {
                while b.get(i) == Some(&b'$') {
                    i += 1;
                }
            }
            b'$' => match closing_dollar(b, i + 1) {
                Some(end) => {
                    plain.push_str(&text[from..i]);
                    if !plain.is_empty() {
                        out.push((false, std::mem::take(&mut plain)));
                    }
                    out.push((true, text[i + 1..end].to_string()));
                    i = end + 1;
                    from = i;
                }
                None => i += 1,
            },
            _ => i += 1,
        }
    }
    plain.push_str(&text[from..]);
    if !plain.is_empty() {
        out.push((false, plain));
    }
    out
}

/// Where the `$` closing inline math that starts at `start` is, if anywhere.
pub(crate) fn closing_dollar(b: &[u8], start: usize) -> Option<usize> {
    if b.get(start).is_none_or(u8::is_ascii_whitespace) {
        return None;
    }
    let mut j = start;
    while j < b.len() {
        match b[j] {
            b'\\' => j += 2,
            b'$' if b.get(j + 1) == Some(&b'$') => return None,
            b'$' if b[j - 1].is_ascii_whitespace() || b.get(j + 1).is_some_and(u8::is_ascii_digit) => j += 1,
            b'$' => return Some(j),
            _ => j += 1,
        }
    }
    None
}

/// Part of every equation picture's file name, so exporters can tell them apart.
pub const PICTURE_MARK: &str = "markcraft-math";

/// The document with each equation swapped for a picture of it (drawn at
/// twice its size, files named "…@2x.png" in a temporary folder), for PDF,
/// Word, RTF and image export. Equations that can't be drawn stay as TeX.
pub fn into_pictures(md: &str) -> String {
    if !md.contains('$') {
        return md.to_string();
    }
    let dir = std::env::temp_dir().join(format!("{PICTURE_MARK}-{}", std::process::id()));
    crate::live::map_math(md, &mut |tex, display| {
        let original = if display { format!("$$\n{tex}\n$$") } else { format!("${tex}$") };
        let Ok(png) = png_bytes(tex, display, 15.0) else { return original };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&(tex, display), &mut h);
        let file = dir.join(format!("{PICTURE_MARK}-{:016x}@2x.png", std::hash::Hasher::finish(&h)));
        if std::fs::create_dir_all(&dir).is_err() || std::fs::write(&file, png).is_err() {
            return original;
        }
        let alt: String = tex.chars().map(|c| if matches!(c, '[' | ']' | '\n' | '\r') { ' ' } else { c }).collect();
        let alt = alt.replace('\\', "\\\\");
        if display { format!("![{alt}](<{}>)", file.display()) } else { format!("![{alt}](<{}>)", file.display()) }
    })
}

/// What the editor knows about one equation.
pub enum State {
    Drawing,
    Ready { tex: egui::TextureHandle, size: [f32; 2], depth: f32 },
    Failed(String),
}

/// An equation as drawn: its TeX, $$ or not, the font size's bits and the colour.
type Key = (String, bool, u32, [u8; 3]);

/// Equations drawn so far, plus the batch being drawn in the background.
/// Like diagram.rs's `Diagrams`: call `update` each frame with the
/// document's equations, then `get` each one.
#[derive(Default)]
pub struct Equations {
    done: HashMap<Key, State>,
    /// Where the background batch's pictures arrive, one by one.
    busy: Option<mpsc::Receiver<(Key, Result<Picture, String>)>>,
    /// Equations in that batch still to come.
    queued: HashSet<Key>,
    /// Each equation's latest picture (in any size or colour), shown while
    /// it's redrawn after a theme or font size change so the page doesn't jump.
    latest: HashMap<(String, bool), Key>,
    size: f32,
    color: [u8; 3],
    made: usize,
}

/// Most equations drawn in one background batch, so new ones don't wait long behind old ones.
const BATCH: usize = 48;

impl Equations {
    /// Collects finished pictures and starts drawing the document's other
    /// equations (`wanted`: TeX and whether it's a $$ block) at this font
    /// size and colour. Never waits for MathJax.
    pub fn update(&mut self, ctx: &egui::Context, wanted: &[(String, bool)], size: f32, color: [u8; 3]) {
        self.size = size;
        self.color = color;
        if let Some(rx) = &self.busy {
            loop {
                match rx.try_recv() {
                    Ok((key, r)) => {
                        self.queued.remove(&key);
                        let st = match r {
                            Ok(p) => {
                                let img = egui::ColorImage::from_rgba_unmultiplied(p.px, &p.rgba);
                                self.made += 1;
                                let tex = ctx.load_texture(format!("math-{}", self.made), img, egui::TextureOptions::LINEAR);
                                self.latest.insert((key.0.clone(), key.1), key.clone());
                                State::Ready { tex, size: p.size(), depth: p.depth }
                            }
                            Err(e) => State::Failed(e),
                        };
                        self.done.insert(key, st);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        for key in self.queued.drain() {
                            self.done.insert(key, State::Failed("The equation couldn't be drawn.".into()));
                        }
                        self.busy = None;
                        break;
                    }
                }
            }
        }
        let key = |(tex, display): &(String, bool)| (tex.clone(), *display, size.to_bits(), color);
        if self.busy.is_none() {
            let mut batch: Vec<Key> = Vec::new();
            for w in wanted {
                let k = key(w);
                if !self.done.contains_key(&k) && !batch.contains(&k) {
                    batch.push(k);
                    if batch.len() == BATCH {
                        break;
                    }
                }
            }
            if !batch.is_empty() {
                let (tx, rx) = mpsc::channel();
                let c = ctx.clone();
                self.queued = batch.iter().cloned().collect();
                std::thread::spawn(move || {
                    for k in batch {
                        // A broken equation must never take the editor down with it.
                        let r = std::panic::catch_unwind(|| render(&k.0, k.1, f32::from_bits(k.2), k.3))
                            .unwrap_or_else(|_| Err("The equation couldn't be drawn.".into()));
                        if tx.send((k, r)).is_err() {
                            break;
                        }
                        c.request_repaint();
                    }
                });
                self.busy = Some(rx);
            }
        }
        // Forget equations no longer in the document (keeping some for undo).
        if self.done.len() > wanted.len() + 256 {
            let keep: HashSet<Key> = wanted.iter().map(key).chain(self.latest.values().cloned()).collect();
            self.done.retain(|k, _| keep.contains(k));
            self.latest.retain(|_, k| self.done.contains_key(k));
        }
    }

    /// What to show for an equation at the size and colour of the last
    /// `update`: its picture, its last picture while a new one is drawn, or
    /// why it couldn't be drawn.
    pub fn get(&self, tex: &str, display: bool) -> &State {
        static DRAWING: State = State::Drawing;
        let key = (tex.to_string(), display, self.size.to_bits(), self.color);
        match self.done.get(&key) {
            Some(s) => s,
            None => self.latest.get(&(key.0, display)).and_then(|k| self.done.get(k)).unwrap_or(&DRAWING),
        }
    }

    /// Whether equations are being drawn in the background.
    pub fn is_busy(&self) -> bool {
        self.busy.is_some()
    }
}

// ---- MathJax ----

/// One equation as MathJax's SVG, made on the "mathjax" thread.
fn mathjax(tex: &str, display: bool) -> Result<String, String> {
    if tex.trim().is_empty() {
        return Err("The equation is empty.".into());
    }
    static MATHJAX: Mutex<MathJax> = Mutex::new(MathJax::new(MEMORY, MOST_MEMORY));
    MATHJAX.lock().unwrap_or_else(|e| e.into_inner()).typeset(tex, display)
}

/// MathJax, started when it's first needed and again after it ran out of memory.
struct MathJax {
    running: Option<Running>,
    /// What to put back when it starts again, oldest first.
    definitions: Vec<Definition>,
    /// How many of those there may be before `tidy` looks for ones to drop.
    tidy_at: usize,
    /// See `Memory`.
    limit: usize,
    most: usize,
}

/// An equation that changed what MathJax remembers from one equation to the
/// next: \newcommand and the like, colours, labels (vendor/mathjax/build/
/// faster.mjs has them all).
struct Definition {
    tex: String,
    display: bool,
    /// Which of its definitions was the last that changed something. MathJax
    /// is stopped there when the equation is only run to put them back, so
    /// what made it run out of memory further on doesn't happen again.
    last: u32,
    /// The names it gave a meaning.
    names: HashSet<String>,
}

/// The thread MathJax runs on (a JavaScript engine can't be shared between threads).
struct Running {
    ask: mpsc::Sender<Ask>,
    answers: mpsc::Receiver<Answer>,
    seen: Arc<Mutex<Seen>>,
}

struct Ask {
    tex: String,
    display: bool,
    /// Only put its definitions back: stop at this one.
    stop: Option<u32>,
}

enum Answer {
    Done(Result<String, String>),
    /// It was the last one: this MathJax has ended.
    Over(Result<String, String>),
}

/// How often MathJax is started again to put definitions back, leaving out one
/// more each time it runs out of memory over them. Then it does without them all.
const TRIES: usize = 4;

/// Most definitions kept before looking for ones that have been replaced.
const DEFINITIONS: usize = 256;

impl MathJax {
    const fn new(limit: usize, most: usize) -> MathJax {
        MathJax { running: None, definitions: Vec::new(), tidy_at: DEFINITIONS, limit, most }
    }

    fn typeset(&mut self, tex: &str, display: bool) -> Result<String, String> {
        let running = self.running()?;
        let answer = running.ask(tex, display, None);
        let new = std::mem::take(&mut running.seen.lock().unwrap_or_else(|e| e.into_inner()).definitions);
        self.definitions.extend(new);
        self.tidy();
        match answer {
            Answer::Done(r) => r,
            Answer::Over(r) => {
                self.running = None;
                r
            }
        }
    }

    /// MathJax with everything defined so far.
    fn running(&mut self) -> Result<&mut Running, String> {
        let mut tries = 0;
        while self.running.is_none() {
            let new = Running::start(self.limit, self.most)?;
            match self.definitions.iter().position(|d| matches!(new.ask(&d.tex, d.display, Some(d.last)), Answer::Over(_))) {
                None => self.running = Some(new),
                Some(bad) => {
                    self.definitions.remove(bad);
                    tries += 1;
                    if tries == TRIES {
                        self.definitions.clear();
                    }
                }
            }
        }
        self.running.as_mut().ok_or_else(|| FAILED.into())
    }

    /// Now and then, drops equations whose every definition was replaced by a
    /// later one, as happens while someone types a \newcommand.
    fn tidy(&mut self) {
        if self.definitions.len() < self.tidy_at {
            return;
        }
        let mut later = HashSet::new();
        let mut kept: Vec<Definition> = Vec::new();
        for d in std::mem::take(&mut self.definitions).into_iter().rev() {
            if d.names.iter().any(|n| !later.contains(n)) {
                later.extend(d.names.iter().cloned());
                kept.push(d);
            }
        }
        kept.reverse();
        self.tidy_at = DEFINITIONS.max(2 * kept.len());
        self.definitions = kept;
    }
}

impl Running {
    /// Starts a thread, and MathJax on it.
    fn start(limit: usize, most: usize) -> Result<Running, String> {
        let (ask, asked) = mpsc::channel::<Ask>();
        let (reply, answers) = mpsc::channel();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let seen_there = seen.clone();
        let out = reply.clone();
        let body = move || {
            // Owned in here, so that it's gone before the answer that says so.
            let work = || -> Result<String, String> {
                let on_out = Box::new({
                    let out = out.clone();
                    move || drop(out.send(Answer::Over(Err(TOO_BIG.into()))))
                });
                let mut engine = Engine::start(limit, most, on_out, seen_there)?;
                let _ = reply.send(Answer::Done(Ok(String::new())));
                for Ask { tex, display, stop } in asked {
                    let r = match stop {
                        Some(stop) => engine.define(&tex, display, stop),
                        None => engine.render(&tex, display),
                    };
                    if engine.memory.0.full() {
                        return r;
                    }
                    let _ = reply.send(Answer::Done(r));
                }
                Err(FAILED.into())
            };
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).unwrap_or_else(|_| Err(FAILED.into()));
            let _ = out.send(Answer::Over(r));
        };
        // Room for deeply nested TeX.
        std::thread::Builder::new().name("mathjax".into()).stack_size(STACK).spawn(body).map_err(|_| "MathJax couldn't start.")?;
        match answers.recv() {
            Ok(Answer::Done(_)) => Ok(Running { ask, answers, seen }),
            Ok(Answer::Over(Err(e))) => Err(e),
            _ => Err("MathJax couldn't start.".into()),
        }
    }

    fn ask(&self, tex: &str, display: bool, stop: Option<u32>) -> Answer {
        let _ = self.ask.send(Ask { tex: tex.to_string(), display, stop });
        self.answers.recv().unwrap_or_else(|_| Answer::Over(Err(FAILED.into())))
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // The ended engine still points at this, so don't leave a big equation in it.
        *self.seen.lock().unwrap_or_else(|e| e.into_inner()) = Seen::default();
    }
}

/// What the running equation has defined.
#[derive(Default)]
struct Seen {
    tex: String,
    display: bool,
    count: u32,
    /// The definition to stop at, when putting them back.
    stop: Option<u32>,
    /// Whether the last of `definitions` is this equation.
    noted: bool,
    /// The equations that changed something, until `MathJax` collects them.
    definitions: Vec<Definition>,
}

impl Seen {
    fn begin(&mut self, tex: &str, display: bool, stop: Option<u32>) {
        *self = Seen { tex: tex.into(), display, count: 0, stop, noted: false, definitions: std::mem::take(&mut self.definitions) };
    }

    /// MathJax defined something; says whether to stop there.
    fn defined(&mut self, name: String, changed: bool) -> bool {
        self.count += 1;
        if self.stop.is_some() {
            return self.stop == Some(self.count);
        }
        if changed {
            if !self.noted {
                self.noted = true;
                self.definitions.push(Definition { tex: self.tex.clone(), display: self.display, last: 0, names: HashSet::new() });
            }
            if let Some(d) = self.definitions.last_mut() {
                d.last = self.count;
                d.names.insert(name);
            }
        }
        false
    }
}

/// MathJax, loaded into a QuickJS JavaScript engine.
struct Engine {
    /// Never dropped: QuickJS can stop the whole program while it frees itself
    /// (see math_memory.rs). `memory` frees everything it has instead.
    js: ManuallyDrop<rquickjs::Context>,
    /// How often the running equation may still be asked whether to go on (see `STEPS`).
    steps: Rc<Cell<u32>>,
    seen: Arc<Mutex<Seen>>,
    /// Once it's full, MathJax may keep what filled it, so start a new one.
    memory: Owned,
}

/// An engine's memory, freed when the engine is dropped.
struct Owned(Rc<Memory>);

impl Drop for Owned {
    fn drop(&mut self) {
        self.0.done();
        // SAFETY: `Engine` hands out nothing that belongs to JavaScript, and never drops it itself.
        unsafe { self.0.free_all() }
    }
}

/// The most work one equation may be, so that runaway TeX becomes an error,
/// not a hang. QuickJS asks about once every 10,000 calls and loop turns.
const STEPS: u32 = 50_000;

/// The memory MathJax may use, in bytes. Past it, an equation fails the next
/// time QuickJS asks whether to go on.
const MEMORY: usize = 512 << 20;

/// The most it may have used by then (in practice it's 1 MB more). Past this,
/// its thread is given up.
const MOST_MEMORY: usize = 768 << 20;

/// The stack of the threads that typeset and draw, and the part of it
/// JavaScript may use before TeX that is nested too deep becomes an error. 16 MB
/// is the most rquickjs takes: for more it turns the check off without a word,
/// and deep TeX then crashes the app.
const STACK: usize = 64 << 20;
const JS_STACK: usize = 16 << 20;

impl Engine {
    /// Call it on a thread with at least `STACK` bytes of stack. If memory runs
    /// out completely, `on_out` is called and the thread never comes back.
    fn start(limit: usize, most: usize, on_out: Box<dyn FnOnce()>, seen: Arc<Mutex<Seen>>) -> Result<Engine, String> {
        let failed = |e: rquickjs::Error| format!("MathJax couldn't start: {e}");
        let memory = Owned(Memory::new(limit, most, on_out));
        let runtime = ManuallyDrop::new(rquickjs::Runtime::new_with_alloc(Allocator(memory.0.clone())).map_err(failed)?);
        runtime.set_max_stack_size(JS_STACK);
        let steps = Rc::new(Cell::new(STEPS));
        let (left, used) = (steps.clone(), memory.0.clone());
        runtime.set_interrupt_handler(Some(Box::new(move || {
            left.set(left.get().saturating_sub(1));
            left.get() == 0 || used.full()
        })));
        let js = ManuallyDrop::new(rquickjs::Context::full(&runtime).map_err(failed)?);
        let code = gunzip(include_bytes!("../vendor/mathjax/mathjax.js.gz")).map_err(|e| e.to_string())?;
        let defined = seen.clone();
        js.with(|js| {
            let font_file = rquickjs::Function::new(js.clone(), |name: String| font_file(&name)).map_err(failed)?;
            js.globals().set("__mc_font_file", font_file).map_err(failed)?;
            let defined = move |name: String, changed: bool| defined.lock().unwrap_or_else(|e| e.into_inner()).defined(name, changed);
            js.globals().set("__mc_defined", rquickjs::Function::new(js.clone(), defined).map_err(failed)?).map_err(failed)?;
            let mut options = rquickjs::context::EvalOptions::default();
            options.strict = false;
            js.eval_with_options::<(), _>(code, options).map_err(|e| format!("MathJax couldn't start: {}", message(&js, e).unwrap_or_default()))
        })?;
        Ok(Engine { js, steps, seen, memory })
    }

    /// A MathJax of a test's own.
    #[cfg(test)]
    fn new() -> Result<Engine, String> {
        let on_out = Box::new(|| {
            eprintln!("MathJax ran out of memory");
            std::process::exit(1);
        });
        Engine::start(MEMORY, MOST_MEMORY, on_out, Default::default())
    }

    fn render(&mut self, tex: &str, display: bool) -> Result<String, String> {
        self.steps.set(STEPS);
        self.js.with(|js| {
            let render: rquickjs::Function = js.globals().get("__mc_render").map_err(|e| e.to_string())?;
            // Each try may stop to load one of the font's glyph files.
            for _ in 0..24 {
                self.seen.lock().unwrap_or_else(|e| e.into_inner()).begin(tex, display, None);
                let out: String = render.call((tex, display)).map_err(|e| match message(&js, e).as_deref() {
                    // QuickJS's own errors: too deep, or over `STEPS` or `MEMORY`.
                    Some("Maximum call stack size exceeded" | "interrupted" | "out of memory") | None => TOO_BIG.to_string(),
                    Some(tex) => tex.to_string(),
                })?;
                if out != "\u{0}retry" {
                    return Ok(escape_attributes(&out));
                }
                js.drain_jobs().map_err(|_| FAILED)?;
            }
            Err(FAILED.into())
        })
    }

    /// Runs an equation that was typeset before only as far as its definition number `stop`.
    fn define(&mut self, tex: &str, display: bool, stop: u32) -> Result<String, String> {
        self.steps.set(STEPS);
        self.seen.lock().unwrap_or_else(|e| e.into_inner()).begin(tex, display, Some(stop));
        self.js.with(|js| {
            let render: rquickjs::Function = js.globals().get("__mc_render").map_err(|e| e.to_string())?;
            // It ends with an error: that's what stops it.
            if let Err(e) = render.call::<_, String>((tex, display)) {
                message(&js, e);
            }
            Ok(String::new())
        })
    }
}

/// What went wrong in JavaScript: for bad TeX, MathJax's message. None if what
/// was thrown isn't an Error.
fn message(js: &rquickjs::Ctx, e: rquickjs::Error) -> Option<String> {
    match e {
        rquickjs::Error::Exception => js.catch().as_exception().and_then(|e| e.message()).filter(|m| m != "null"),
        e => Some(e.to_string()),
    }
}

/// A glyph file from vendor/mathjax/fonts.bin (see vendor/mathjax/build/build.mjs for its layout).
fn font_file(name: &str) -> Option<String> {
    let mut b: &[u8] = include_bytes!("../vendor/mathjax/fonts.bin");
    while b.len() > 2 {
        let n = u16::from_le_bytes([b[0], b[1]]) as usize;
        let key = b.get(2..2 + n)?;
        let len = u32::from_le_bytes(b.get(2 + n..6 + n)?.try_into().ok()?) as usize;
        let data = b.get(6 + n..6 + n + len)?;
        if key == name.as_bytes() {
            return gunzip(data).ok();
        }
        b = &b[6 + n + len..];
    }
    None
}

fn gunzip(data: &[u8]) -> std::io::Result<String> {
    let mut s = String::new();
    flate2::read::GzDecoder::new(data).read_to_string(&mut s)?;
    Ok(s)
}

/// MathJax's SVG with `<` and `>` inside attribute values (its data-latex
/// attributes copy the TeX, like `x < 0`) written as `&lt;` and `&gt;`, so
/// it's valid XML.
fn escape_attributes(svg: &str) -> String {
    let mut out = String::with_capacity(svg.len() + 16);
    let (mut in_tag, mut quote) = (false, None);
    for c in svg.chars() {
        match (c, quote) {
            ('<', Some(_)) => out.push_str("&lt;"),
            ('>', Some(_)) => out.push_str("&gt;"),
            (q, Some(open)) if q == open => {
                quote = None;
                out.push(c);
            }
            ('"' | '\'', None) if in_tag => {
                quote = Some(c);
                out.push(c);
            }
            ('<', None) => {
                in_tag = true;
                out.push(c);
            }
            ('>', None) => {
                in_tag = false;
                out.push(c);
            }
            _ => out.push(c),
        }
    }
    out
}

// ---- Pixels ----

/// Draws MathJax's SVG at `size` points per text em, in `color`.
///
/// Reading, drawing and freeing the SVG each go one call deeper for every
/// element inside another. The SVG reader stops at 1,024 of those, but even
/// that many don't fit on every thread: a program's main thread has 1 MB on
/// Windows. So it all happens on a thread with room to spare.
fn draw(svg: &str, size: f32, color: [u8; 3]) -> Result<Picture, String> {
    std::thread::scope(|threads| {
        let drawing = std::thread::Builder::new().name("equation".into()).stack_size(STACK).spawn_scoped(threads, || draw_here(svg, size, color));
        drawing.map_err(|_| FAILED)?.join().unwrap_or_else(|_| Err(FAILED.into()))
    })
}

/// `draw`, on the calling thread.
fn draw_here(svg: &str, size: f32, color: [u8; 3]) -> Result<Picture, String> {
    // viewBox units are thousandths of an em of math; y = 0 is the baseline.
    let [_, top, w, h] = view_box(svg).ok_or("The equation couldn't be drawn.")?;
    let k = size * MATH_EM * SCALE / 1000.0; // pixels per unit
    if !(k > 0.0 && k.is_finite() && w >= 0.0 && h > 0.0) {
        return Err("The equation couldn't be drawn.".into());
    }
    if w * k > MAX_PX || h * k > MAX_PX {
        return Err(TOO_BIG.into());
    }
    let pad = PAD as f32;
    let px = [(w * k).ceil() as u32 + 2 * PAD, (h * k).ceil() as u32 + 2 * PAD];
    let baseline = pad + -top * k; // pixels from the top
    let hex = format!("#{:02x}{:02x}{:02x}", color[0], color[1], color[2]);
    let svg = with_root_size(svg, w, h).replace("currentColor", &hex);
    let mut opt = usvg::Options::default();
    if svg.contains("<text") {
        // A character MathJax's font lacks is drawn as text.
        opt.fontdb = system_fonts();
    }
    let tree = usvg::Tree::from_str(&svg, &opt).map_err(|e| e.to_string())?;
    let mut pixmap = tiny_skia::Pixmap::new(px[0], px[1]).ok_or("The equation couldn't be drawn.")?;
    resvg::render(&tree, tiny_skia::Transform::from_row(k, 0.0, 0.0, k, pad, pad), &mut pixmap.as_mut());
    let mut rgba = Vec::with_capacity(pixmap.data().len());
    for p in pixmap.pixels() {
        let c = p.demultiply();
        rgba.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
    }
    Ok(Picture { px: [px[0] as usize, px[1] as usize], rgba, depth: (px[1] as f32 - baseline) / SCALE })
}

/// The `<svg>` tag's viewBox: [x, y, width, height].
fn view_box(svg: &str) -> Option<[f32; 4]> {
    let tag = &svg[..svg.find('>')?];
    let at = tag.find("viewBox=\"")? + 9;
    let v: Vec<f32> = tag[at..].split('"').next()?.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    v.try_into().ok()
}

/// The SVG with its outer size set to its viewBox's (MathJax gives it in
/// `ex`, or 100% for numbered equations), so one unit is one unit.
fn with_root_size(svg: &str, w: f32, h: f32) -> String {
    let end = svg.find('>').unwrap_or(0);
    let mut tag = svg[..end].to_string();
    for (name, v) in [(" width=\"", w), (" height=\"", h)] {
        if let Some(a) = tag.find(name) {
            let a = a + name.len();
            if let Some(len) = tag[a..].find('"') {
                tag.replace_range(a..a + len, &v.to_string());
            }
        }
    }
    tag + &svg[end..]
}

/// The computer's fonts, looked up once (finding them takes a moment).
fn system_fonts() -> Arc<usvg::fontdb::Database> {
    static FONTS: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    FONTS
        .get_or_init(|| {
            let mut db = usvg::fontdb::Database::new();
            db.load_system_fonts();
            Arc::new(db)
        })
        .clone()
}

#[cfg(test)]
mod tests {

    #[test]
    fn exports_include_equations() {
        let md = "# M\n\nInline $E=mc^2$ here, price $5.\n\n$$\n\\frac{a}{b}\n$$\n\n`$code$`\n";
        assert_eq!(crate::live::math_items(md), vec![("E=mc^2".to_string(), false), ("\\frac{a}{b}".to_string(), true)]);
        let html = crate::export::to_html(md, "M");
        assert!(html.contains("<span class=\"math\"><svg") && html.contains("<div class=\"math-block\"><svg"), "{html}");
        assert!(html.contains("<code>$code$</code>") && html.contains("price $5"), "{html}");
        let pics = into_pictures(md);
        assert!(pics.contains("@2x.png>)") && pics.contains("`$code$`") && !pics.contains("$E=mc^2$"), "{pics}");
        let doc = crate::docmodel::parse(md, false);
        assert!(doc.blocks.iter().any(|b| matches!(b, crate::docmodel::Block::Image { src, .. } if src.contains(PICTURE_MARK))), "{:?}", doc.blocks);
        if let Ok(out) = std::env::var("MW_SAVE_EXPORT") {
            std::fs::write(format!("{out}.png"), crate::export_more::to_png(md, None).unwrap()).unwrap();
            std::fs::write(format!("{out}.html"), html).unwrap();
        }
    }

    use super::*;

    /// Writes the picture to $MATH_DUMP/name.png when MATH_DUMP is set (to look at it).
    fn dump(name: &str, p: &Picture) {
        if let Ok(dir) = std::env::var("MATH_DUMP") {
            let img = image::RgbaImage::from_raw(p.px[0] as u32, p.px[1] as u32, p.rgba.clone()).unwrap();
            img.save(format!("{dir}/{name}.png")).unwrap();
        }
    }

    #[test]
    fn inline_and_display_have_sane_sizes() {
        let inline = render("E=mc^2", false, 16.0, [0, 0, 0]).expect("inline");
        let [w, h] = inline.size();
        dump("inline", &inline);
        eprintln!("E=mc^2 inline: {w}x{h} pt, depth {}", inline.depth);
        assert!(h >= 16.0 && h <= 32.0, "inline height {h}");
        assert!(w > 40.0 && w < 120.0, "inline width {w}");
        assert!(inline.depth > 0.0 && inline.depth < 4.0, "depth {}", inline.depth);
        let display = render(r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}", true, 16.0, [0, 0, 0]).expect("display");
        dump("display", &display);
        eprintln!("sum display: {:?} pt, depth {}", display.size(), display.depth);
        assert!(display.size()[1] > h * 1.8, "display {:?} vs inline {h}", display.size());
        assert!(display.depth > inline.depth + 5.0, "the limits hang below the baseline");
        // The same sum inline puts its limits at the side, so it's shorter.
        let small = render(r"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}", false, 16.0, [0, 0, 0]).unwrap();
        assert!(small.size()[1] < display.size()[1], "{:?} vs {:?}", small.size(), display.size());
        // Pictures scale with the font size.
        let big = render("E=mc^2", false, 32.0, [0, 0, 0]).unwrap();
        assert!((big.size()[1] / h - 2.0).abs() < 0.15, "{:?}", big.size());
        // Not blank.
        assert!(inline.rgba.chunks(4).filter(|c| c[3] > 0).count() > 100);
    }

    #[test]
    fn draws_every_kind_of_equation() {
        let cases = [
            ("pmatrix", r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", true),
            ("bmatrix", r"A = \begin{bmatrix} 1 & 0 \\ 0 & 1 \end{bmatrix}", true),
            ("aligned", r"\begin{aligned} f(x) &= (x+1)^2 \\ &= x^2 + 2x + 1 \end{aligned}", true),
            ("align", r"\begin{align} a &= b + c \\ d &= e \end{align}", true),
            ("text", r"\text{if } x > 0 \text{ then } \alpha\beta\Gamma\Omega", false),
            ("sqrt", r"\sqrt{x^2+y^2} + \sqrt[3]{8} = x_i^2 + y_{j,k}^{n+1}", false),
            ("mathbb", r"\mathbb{R} \subset \mathbb{C}, \mathcal{L}, \mathfrak{g}, \mathscr{F}", false),
            ("left-right", r"\left( \frac{a}{b} \right) \left[ \int_0^\infty e^{-x^2}\,dx \right]", true),
            ("extensions", r"\boldsymbol{v} + \color{red}{x} + \cancel{y} + \ce{H2O}", false),
            ("arrows", r"A \xrightarrow{f} B \Longrightarrow C \mapsto D \hookrightarrow E", false),
            ("cases", r"|x| = \begin{cases} x & x \ge 0 \\ -x & x < 0 \end{cases}", true),
            ("tag", r"E = mc^2 \tag{1}", true),
            ("cjk", r"\text{面积} = \pi r^2", false),
        ];
        for (name, tex, display) in cases {
            let p = render(tex, display, 16.0, [0, 0, 0]).unwrap_or_else(|e| panic!("{name}: {e}"));
            dump(name, &p);
            assert!(p.px[0] > 20 && p.px[1] > 20, "{name} {:?}", p.px);
            assert!(p.rgba.chunks(4).any(|c| c[3] > 200), "{name} is blank");
        }
        let m = render(r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}", true, 16.0, [0, 0, 0]).unwrap();
        assert!(m.size()[1] > 30.0, "two rows {:?}", m.size());
    }

    #[test]
    fn bad_tex_is_an_error_not_a_panic() {
        let e = render(r"\foo{x}", false, 16.0, [0, 0, 0]).err().expect("unknown command");
        assert!(e.contains("Undefined control sequence"), "{e}");
        let e = render(r"\frac{a}", true, 16.0, [0, 0, 0]).err().expect("missing argument");
        assert!(e.contains("Missing argument"), "{e}");
        assert!(render("x^{2", false, 16.0, [0, 0, 0]).is_err());
        assert!(render(r"\begin{nope} x \end{nope}", true, 16.0, [0, 0, 0]).is_err());
        assert!(render("  ", false, 16.0, [0, 0, 0]).is_err());
        // A macro that never stops, and very deep nesting.
        assert!(render(r"\def\a{\a x}\a", false, 16.0, [0, 0, 0]).is_err());
        let deep = format!("{}x{}", "{".repeat(400), "}".repeat(400));
        let _ = render(&deep, false, 16.0, [0, 0, 0]);
        // So deep that it would run over the end of the stack, or out of memory.
        for (open, n) in [("{", 5_000), ("x^{", 5_000), ("{", 50_000)] {
            let deep = format!("{}x{}", open.repeat(n), "}".repeat(n));
            let e = render(&deep, false, 16.0, [0, 0, 0]).err().expect("too deep");
            assert_eq!(e, TOO_BIG, "{n} of {open}");
        }
        // MathJax still works afterwards.
        assert!(render("x+1", false, 16.0, [0, 0, 0]).is_ok());
    }

    /// Runs the rest of the test `name` in a process of its own, since what it
    /// checks for would end this one and every test in it.
    fn alone(name: &str, test: impl FnOnce()) {
        if std::env::var_os("MW_MATH_TEST").is_some() {
            return test();
        }
        let exe = std::env::current_exe().unwrap();
        let name = format!("math::tests::{name}");
        let out = std::process::Command::new(exe).args(["--exact", &name, "--nocapture"]).env("MW_MATH_TEST", "1").output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(text.contains("running 1 test"), "{name} isn't there:\n{text}");
        assert!(out.status.success(), "{name} ended with {}:\n{text}", out.status);
    }

    /// MathJax as it is in the app, and more than fits in its memory.
    #[test]
    fn an_equation_that_fills_the_memory_is_only_too_big() {
        alone("an_equation_that_fills_the_memory_is_only_too_big", || {
            assert_eq!(svg(&r"\mathbb{R}".repeat(32_400), true), Err(TOO_BIG.into()));
            assert!(svg("x+1", false).is_ok());
        });
    }

    #[test]
    fn memory_can_run_out_anywhere() {
        alone("memory_can_run_out_anywhere", || {
            let tex = r"\mathbb{R}\frac{1}{x_{2}}\sqrt{\text{a b}}\ce{H2O}\left(\cancel{y}\right)".repeat(400);
            // MathJax needs about 13 MB to start and this equation far more, so
            // memory runs out while it starts, reads the TeX, lays it out and writes the SVG.
            for i in 0..40 {
                let limit = (1 << 20) + i * 712_345;
                // Interrupted past the limit, or nothing left at all.
                let most = if i % 2 == 0 { limit } else { MOST_MEMORY };
                let mut m = MathJax::new(limit, most);
                let r = m.typeset(&tex, true);
                assert!(r.is_err(), "{limit} bytes were enough");
                assert!(m.running.is_none(), "{limit} bytes: MathJax wasn't started again");
                m.limit = MEMORY;
                m.most = MOST_MEMORY;
                if i % 8 < 2 {
                    assert!(m.typeset("x+1", false).is_ok(), "after {limit} bytes");
                }
            }
        });
    }

    /// Kinds of nesting, how deep MarkCraft 1.2.6 drew each, and how deep it has
    /// to be drawn now: on Windows, and on a Mac or Linux. Measured on 2026-12-29
    /// on GitHub's runners (windows-latest, macos-15, ubuntu-22.04), one level at
    /// a time. 1.2.6 (the tag v1.2.6) drew the same depth on all three. The other
    /// two are about nine tenths of the deepest that QuickJS drew there, the lower
    /// of Mac and Linux; a level takes it more stack on Windows.
    /// Don't lower one because the test fails: equations got less deep.
    const NESTED: &[(&str, &str, usize, usize, usize)] = &[
        ("{", "}", 26, 150, 630),
        (r"\sqrt{", "}", 26, 150, 455),
        (r"\frac{1}{", "}", 44, 285, 910),
        ("x^{", "}", 16, 96, 410),
        (r"\left(", r"\right)", 58, 330, 910),
        (r"\text{a $", "$}", 18, 103, 430),
        (r"\mbox{$", "$}", 24, 148, 630),
        (r"\color{red}{", "}", 13, 76, 325),
        (r"\href{a}{", "}", 40, 260, 1_080),
        (r"\class{a}{", "}", 40, 260, 1_080),
        (r"\style{opacity:.9}{", "}", 40, 260, 1_080),
        (r"\href{a}{\style{opacity:.9}{", "}}", 18, 130, 560),
        (r"\overline{", "}", 37, 230, 950),
        (r"\underline{", "}", 35, 230, 910),
        (r"\overbrace{", "}", 15, 90, 385),
        (r"\begin{matrix}", r"\end{matrix}", 11, 72, 300),
        (r"\phantom{", "}", 9, 76, 325),
        (r"\cancel{", "}", 16, 150, 455),
        (r"\enclose{circle}{", "}", 13, 150, 455),
        (r"\bbox[border:1px solid red]{", "}", 11, 158, 390),
        (r"\boxed{", "}", 2, 49, 210),
        (r"\mathord{", "}", 3, 150, 630),
        (r"\vcenter{", "}", 0, 150, 400),
    ];

    /// One of `NESTED`, as deep as it has to be drawn on this system, or `most`.
    fn nested(open: &str, most: usize) -> String {
        let (_, close, before, windows, others) = NESTED.iter().find(|n| n.0 == open).unwrap();
        let n = most.min(if cfg!(windows) { *windows } else { *others });
        assert!(n >= *before, "{open} was drawn {before} deep in 1.2.6");
        eprintln!("{n} of {open}"); // the last one is the one that crashed
        format!("{}x{}", open.repeat(n), close.repeat(n))
    }

    /// The program's main thread has 1 MB on Windows, and some of it is in use
    /// by the time an export draws: these get half.
    const SMALL: usize = 512 << 10;

    #[test]
    fn deep_nesting_fits_on_a_small_stack() {
        alone("deep_nesting_fits_on_a_small_stack", || {
            // Four at a time, each with its own MathJax: the last few are slow this deep.
            let left = Mutex::new(NESTED.to_vec());
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    let small = std::thread::Builder::new().stack_size(SMALL).spawn_scoped(scope, || {
                        let mut mathjax = MathJax::new(MEMORY, MOST_MEMORY);
                        loop {
                            let Some((open, ..)) = left.lock().unwrap().pop() else { return };
                            let picture = mathjax.typeset(&nested(open, usize::MAX), true).and_then(|svg| draw(&svg, 2.0, [0, 0, 0]));
                            assert!(picture.is_ok(), "{open}: {:?}", picture.err());
                        }
                    });
                    small.unwrap();
                }
            });
        });
    }

    /// As many elements inside each other as the SVG reader takes, whatever MathJax makes.
    fn deepest_svg(n: usize) -> String {
        let (open, close) = (r#"<g opacity="0.9" transform="translate(1 0)">"#.repeat(n), "</g>".repeat(n));
        format!(r#"<svg xmlns="http://www.w3.org/2000/svg" width="1ex" height="1ex" viewBox="0 -500 900 900">{open}<path d="M0 0H99V99Z"/>{close}</svg>"#)
    }

    #[test]
    fn the_deepest_svg_fits_on_a_small_stack() {
        alone("the_deepest_svg_fits_on_a_small_stack", || {
            let small = std::thread::Builder::new().stack_size(SMALL).spawn(|| {
                assert!(draw(&deepest_svg(1_020), 2.0, [0, 0, 0]).is_ok());
                assert!(draw(&deepest_svg(1_030), 2.0, [0, 0, 0]).is_err());
                assert!(draw(&deepest_svg(100_000), 2.0, [0, 0, 0]).is_err());
            });
            small.unwrap().join().unwrap();
        });
    }

    /// The test above means something: the same SVG overflows that stack when
    /// it's drawn right there. (On Windows only, since elsewhere each crash may
    /// leave a crash report on the computer.)
    #[cfg(windows)]
    #[test]
    fn the_deepest_svg_overflows_a_small_stack() {
        if std::env::var_os("MW_MATH_TEST").is_some() {
            let small = std::thread::Builder::new().stack_size(SMALL).spawn(|| draw_here(&deepest_svg(1_020), 2.0, [0, 0, 0]).is_ok());
            println!("drawn: {:?}", small.unwrap().join());
            return;
        }
        let test = ["--exact", "math::tests::the_deepest_svg_overflows_a_small_stack", "--nocapture"];
        let out = std::process::Command::new(std::env::current_exe().unwrap()).args(test).env("MW_MATH_TEST", "1").output().unwrap();
        let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert!(!out.status.success() && text.contains("overflowed its stack"), "{}:\n{text}", out.status);
    }

    #[test]
    fn deep_nesting_can_be_exported() {
        alone("deep_nesting_can_be_exported", || {
            let small = std::thread::Builder::new().stack_size(1 << 20).spawn(|| {
                let over = format!("$$\n{}\n$$\n", nested(r"\overline{", usize::MAX));
                assert_eq!(into_pictures(&over).matches("@2x.png>)").count(), 1);
                // Its picture grows with each level: past 407 it's over MAX_PX at this size, as in 1.2.6.
                let md = format!("$$\n{}\n$$\n", nested(r"\cancel{", 380));
                assert!(crate::export::to_html(&md, "M").contains("math-block\"><svg"));
                let to = std::env::temp_dir().join(format!("markcraft-deep-{}", std::process::id()));
                std::fs::create_dir_all(&to).unwrap();
                crate::pdf_export::write(&md, "M", None, &to.join("m.pdf")).unwrap();
                crate::docx_export::write(&md, "M", None, &to.join("m.docx")).unwrap();
                std::fs::remove_dir_all(&to).unwrap();
                assert!(crate::export_more::to_rtf(&md, None).contains("\\pict"));
                crate::export_more::to_epub(&md, "M", None).unwrap();
                crate::export_more::to_png(&md, None).unwrap();
            });
            small.unwrap().join().unwrap();
        });
    }

    /// An SVG without the number MathJax gives each equation.
    fn unnumbered(svg: Result<String, String>) -> String {
        regex::Regex::new(r"MJX-\d+-").unwrap().replace_all(&svg.unwrap(), "MJX-").into_owned()
    }

    #[test]
    fn definitions_outlive_running_out_of_memory() {
        let mut m = MathJax::new(90 << 20, MOST_MEMORY);
        let big = format!("{}x{}", "{".repeat(50_000), "}".repeat(50_000));
        for tex in [
            r"\newcommand{\R}{\mathbb{R}} a",
            r"\def\x{1}",
            r"\let\y\x",
            r"\def\x{2} \x",
            // One that defines while another definition is used, and one in an equation with a mistake.
            r"\def\make{\def\made{M}}",
            r"\make",
            r"\def\kept{K} \nope",
            r"\definecolor{mine}{rgb}{1,0.5,0} \newenvironment{en}{[}{]} \DeclareMathOperator{\op}{op}",
            r"\unicode[0.9,0.1][Georgia]{x22D6}",
            r"\let\|\alpha \let\gone\undefined",
        ] {
            let _ = m.typeset(tex, false);
        }
        assert!(m.typeset(r"\label{eq} E \tag{7}", true).is_ok());
        // Defined just before memory runs out.
        assert_eq!(m.typeset(&format!(r"\def\late{{L}} {big}"), true), Err(TOO_BIG.into()));
        assert!(m.running.is_none());
        // Without asking for them before the restart (it would show if the order was wrong).
        let used = [r"\R + 1", r"\x\y", r"\made\kept\late", r"\color{mine} \op \begin{en} a \end{en}", r"\unicode{x22D6}", r"\|", r"\eqref{eq}"];
        let after: Vec<String> = used.iter().map(|tex| unnumbered(m.typeset(tex, false))).collect();
        // The same as in a MathJax that never ran out.
        let mut other = MathJax::new(MEMORY, MOST_MEMORY);
        for tex in [
            r"\newcommand{\R}{\mathbb{R}} \def\x{1} \let\y\x \def\x{2} \def\made{M} \def\kept{K} \def\late{L}",
            r"\definecolor{mine}{rgb}{1,0.5,0} \newenvironment{en}{[}{]} \DeclareMathOperator{\op}{op}",
            r"\unicode[0.9,0.1][Georgia]{x22D6}",
            r"\let\|\alpha",
        ] {
            other.typeset(tex, false).unwrap();
        }
        other.typeset(r"\label{eq} E \tag{7}", true).unwrap();
        for (tex, after) in used.iter().zip(after) {
            assert_eq!(after, unnumbered(other.typeset(tex, false)), "{tex}");
        }
        assert!(m.typeset(r"\gone", false).is_err());
    }

    #[test]
    fn a_definition_that_runs_out_of_memory_is_left_out() {
        let mut m = MathJax::new(90 << 20, MOST_MEMORY);
        m.typeset(r"\def\first{1}", false).unwrap();
        // Its definition comes after what fills the memory...
        let big = r"\mathbb{R}".repeat(20_000);
        m.definitions.push(Definition { tex: format!(r"{big} \def\never{{N}}"), display: true, last: 1, names: HashSet::from(["never".into()]) });
        m.typeset(r"\def\last{2}", false).unwrap();
        m.running = None;
        // ...so it's tried once, and the others are still there.
        assert!(m.typeset(r"\first\last", false).is_ok());
        assert_eq!(m.definitions.iter().map(|d| d.tex.as_str()).collect::<Vec<_>>(), [r"\def\first{1}", r"\def\last{2}"]);
        assert!(m.typeset(r"\never", false).is_err());
    }

    #[test]
    fn replaced_definitions_are_dropped() {
        let mut m = MathJax::new(MEMORY, MOST_MEMORY);
        m.typeset(r"\def\a{A} \def\b{B}", false).unwrap();
        for _ in 0..3 {
            m.typeset(r"\def\a{A} \def\b{B}", false).unwrap();
        }
        assert_eq!(m.definitions.len(), 1, "defining the same again changes nothing");
        for i in 0..2 * DEFINITIONS {
            m.typeset(&format!(r"\def\a{{{i}}}"), false).unwrap();
        }
        assert!(m.definitions.len() <= DEFINITIONS, "{}", m.definitions.len());
        let now = unnumbered(m.typeset(r"\a\b", false));
        m.running = None;
        assert_eq!(unnumbered(m.typeset(r"\a\b", false)), now);
    }

    #[test]
    fn colour_follows_the_argument() {
        let teal = [0x12, 0x9a, 0x8c];
        let p = render(r"\frac{a}{b} + \sqrt{x}", false, 16.0, teal).unwrap();
        let inked: Vec<&[u8]> = p.rgba.chunks(4).filter(|c| c[3] > 0).collect();
        assert!(!inked.is_empty());
        for c in &inked {
            // Faint edge pixels lose a little precision being un-premultiplied.
            let off = (0..3).map(|i| (c[i] as i32 - teal[i] as i32).abs()).max().unwrap();
            assert!(off as f32 <= 1.0 + 255.0 / c[3] as f32, "pixel {c:?}");
        }
        assert!(inked.iter().any(|c| c[3] == 255 && c[..3] == teal));
        // Transparent elsewhere.
        assert!(p.rgba.chunks(4).any(|c| c[3] == 0));
        // \color still wins.
        let red = render(r"\color{red}{x}", false, 16.0, teal).unwrap();
        assert!(red.rgba.chunks(4).any(|c| c[3] == 255 && c[0] == 255 && c[1] == 0));
    }

    #[test]
    fn svg_and_png_for_export() {
        let s = svg("a^2+b^2=c^2", false).unwrap();
        assert!(s.starts_with("<svg") && s.ends_with("</svg>") && s.contains("currentColor") && s.contains("ex\""));
        let png = png_bytes(r"\frac{1}{2}", true, 16.0).unwrap();
        let img = image::load_from_memory(&png).unwrap().to_rgba8();
        assert!(img.pixels().any(|p| p.0 == [0, 0, 0, 255]));
    }

    #[test]
    fn splits_inline_math() {
        let t = |s: &str| split_inline(s).into_iter().map(|(m, s)| if m { format!("[{s}]") } else { s }).collect::<Vec<_>>().join("|");
        assert_eq!(t("$5 and $10"), "$5 and $10");
        assert_eq!(t("$x$"), "[x]");
        assert_eq!(t("Energy $E=mc^2$ is $x_1$."), "Energy |[E=mc^2]| is |[x_1]|.");
        assert_eq!(t(r"costs \$5 or $x$"), "costs $5 or |[x]");
        assert_eq!(t(r"\$x$"), "$x$");
        assert_eq!(t(r"$\$5$"), r"[\$5]");
        assert_eq!(t("$ x$ and $x $"), "$ x$ and $x $");
        assert_eq!(t("$x$5"), "$x$5");
        assert_eq!(t("$$x$$"), "$$x$$");
        assert_eq!(t(r"$a \\ b$ é $y$"), r"[a \\ b]| é |[y]");
        assert_eq!(t("no math"), "no math");
        assert!(split_inline("").is_empty());
    }

    #[test]
    fn twenty_inline_equations_are_quick() {
        // Its own MathJax, so the other tests' equations don't queue in front.
        let timing = std::thread::Builder::new().stack_size(64 << 20).spawn(|| {
            let t = std::time::Instant::now();
            let mut engine = Engine::new().unwrap();
            let start = t.elapsed();
            let t = std::time::Instant::now();
            draw(&engine.render("x", false).unwrap(), 16.0, [0, 0, 0]).unwrap();
            let first = t.elapsed();
            let t = std::time::Instant::now();
            for i in 0..20 {
                let tex = format!(r"x_{{{i}}}^2 + \alpha_{i} = \frac{{{i}}}{{y+{i}}} \le \sqrt{{n_{i}}}");
                draw(&engine.render(&tex, false).unwrap(), 16.0, [0, 0, 0]).unwrap();
            }
            (start, first, t.elapsed())
        });
        let (start, first, twenty) = timing.unwrap().join().unwrap();
        eprintln!("MathJax start {start:?}, first equation {first:?}, 20 more inline equations {twenty:?}");
        assert!(twenty.as_secs_f32() < 0.5, "{twenty:?}");
    }

    /// vendor/mathjax/build/faster.mjs rewrites parts of MathJax to run quicker.
    /// These are hashes of the SVG that MathJax drew before it did; a new
    /// MathJax version may change them, faster.mjs may not.
    #[test]
    fn faster_mathjax_draws_the_same() {
        let cases: &[(&str, bool, u64)] = &[
            (r#"x_{1}^2 + \alpha_1 = \frac{1}{y+1} \le \sqrt{n_1}"#, false, 0x6665edc8fa17f97d),
            (r#"\sum_{i=1}^{n} i = \frac{n(n+1)}{2}"#, true, 0x580acb33490a0845),
            (r#"\begin{pmatrix} a & b \\ c & d \end{pmatrix}"#, true, 0x22c0f2258edb7780),
            (r#"\begin{align} a &= b + c \\ d &= e \tag{2} \end{align}"#, true, 0x46ba49811d0de518),
            (r#"\text{if } x > 0 \text{ and "y" < 1 \& so } \mathbb{R}, \mathcal{L}"#, false, 0x4bdb9d200bb7ea7d),
            (r#"\left( \frac{a}{b} \right) \left[ \int_0^\infty e^{-x^2}\,dx \right]"#, true, 0x489f4e19f376859f),
            (r#"\boldsymbol{v} + \color{red}{x} + \cancel{y} + \ce{H2O}"#, false, 0x39cd7c09bf8cd81f),
            (r#"\newcommand{\twice}[1]{#1 + #1} \twice{q} \bbox[yellow,5px]{y}"#, false, 0x28d7ad97d4c0256),
            (r#"\twice{z} \xrightarrow{f} \overbrace{a+b}^{n} \hat{x} \operatorname{argmax}_\theta"#, false, 0x93bb3e29e8ba4520),
            (r#"|x| = \begin{cases} x & x \ge 0 \\ -x & x < 0 \end{cases}"#, true, 0xb517311d76a056b8),
            (r#"\begin{array}{c|c} a & b \\ \hline c & d \end{array} \href{https://example.com/?a=1&b=2}{x} \verb|a<b|"#, false, 0x5b60eae20b3a694d),
        ];
        let drawn = std::thread::Builder::new().stack_size(64 << 20).spawn(|| {
            let mut engine = Engine::new().unwrap();
            cases.iter().map(|(tex, display, _)| engine.render(tex, *display)).collect::<Vec<_>>()
        });
        for ((tex, display, want), got) in cases.iter().zip(drawn.unwrap().join().unwrap()) {
            let svg = got.unwrap_or_else(|e| panic!("{tex}: {e}"));
            // FNV-1a
            let hash = svg.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3));
            assert_eq!(hash, *want, "{tex} (display: {display}) hashes to {hash:#x}:\n{svg}");
        }
    }

    #[test]
    fn equations_cache_draws_in_the_background() {
        let ctx = egui::Context::default();
        let mut eq = Equations::default();
        let wanted = vec![("a+b".to_string(), false), (r"\int_0^1 x\,dx".to_string(), true), (r"\nope".to_string(), false)];
        let t = std::time::Instant::now();
        eq.update(&ctx, &wanted, 16.0, [0, 0, 0]);
        assert!(t.elapsed().as_millis() < 50, "update must not wait for MathJax");
        assert!(eq.is_busy());
        while eq.is_busy() && t.elapsed().as_secs() < 30 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            eq.update(&ctx, &wanted, 16.0, [0, 0, 0]);
        }
        assert!(matches!(eq.get("a+b", false), State::Ready { size, .. } if size[1] > 10.0));
        assert!(matches!(eq.get(r"\int_0^1 x\,dx", true), State::Ready { .. }));
        assert!(matches!(eq.get(r"\nope", false), State::Failed(_)));
        // A new colour redraws, showing the old picture meanwhile.
        eq.update(&ctx, &wanted, 16.0, [255, 255, 255]);
        assert!(matches!(eq.get("a+b", false), State::Ready { .. }));
        assert!(matches!(eq.get("other", false), State::Drawing));
    }
}
