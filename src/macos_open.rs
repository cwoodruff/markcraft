//! macOS: receive the files Finder asks MarkCraft to open.
//!
//! When you double-click a Markdown file (or drop one on the Dock icon), macOS
//! doesn't pass it on the command line; it sends the running app an "open
//! documents" message, which AppKit hands to the app delegate's
//! `application:openURLs:`. winit's delegate doesn't have that method, so we
//! add it just before launching finishes (when AppKit decides where to deliver
//! the files) and queue the paths for the editor to open.
//!
//! Quitting works the same way. Cmd+Q, Quit in the Dock and logging out ask the
//! delegate's `applicationShouldTerminate:`, which winit doesn't have either:
//! without it MarkCraft ended there and then, with no question about unsaved
//! changes. Ours first lets the window take in what was typed, then lets it quit
//! when there is nothing to ask. Otherwise it says no, and the window closes
//! itself the way its close button does.

use crate::GIVE_UP;
use eframe::egui;
use objc2::runtime::{AnyClass, AnyObject, ClassBuilder, NSObject, Sel};
use objc2::{ClassType, class, msg_send, sel};
use std::ffi::{CStr, c_char};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

static PENDING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());
static CTX: OnceLock<egui::Context> = OnceLock::new();

/// Testing aid: with MW_LOG=/path/file, appends a line to that file.
pub fn debug_log(msg: &str) {
    if let Some(p) = std::env::var_os("MW_LOG") {
        use std::io::Write;
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{msg}");
        }
    }
}

/// Files waiting to be opened.
pub fn take() -> Vec<PathBuf> {
    std::mem::take(&mut *PENDING.lock().unwrap())
}

/// Lets the queue wake the window when a file arrives.
pub fn set_context(ctx: egui::Context) {
    let _ = CTX.set(ctx);
}

/// `application:openURLs:` added to the app delegate.
extern "C-unwind" fn open_urls(_this: &AnyObject, _cmd: Sel, _app: *mut AnyObject, urls: *mut AnyObject) {
    debug_log("application:openURLs: called");
    if urls.is_null() {
        return;
    }
    let mut got = Vec::new();
    unsafe {
        let n: usize = msg_send![urls, count];
        for i in 0..n {
            let url: *mut AnyObject = msg_send![urls, objectAtIndex: i];
            if url.is_null() {
                continue;
            }
            let path: *mut AnyObject = msg_send![url, path];
            if path.is_null() {
                continue;
            }
            let s: *const c_char = msg_send![path, UTF8String];
            if !s.is_null() {
                got.push(PathBuf::from(CStr::from_ptr(s).to_string_lossy().into_owned()));
            }
        }
    }
    PENDING.lock().unwrap().extend(got);
    bring_forward();
}

/// MarkCraft stands still while it asks about unsaved changes, so a quit sent
/// meanwhile arrives just after the answer, which was meant for it too.
const JUST_ANSWERED: Duration = Duration::from_secs(1);

static QUIT: Mutex<Quit> = Mutex::new(Quit { ask_first: false, put_off: None, show: false, stayed: None, forced: false });

struct Quit {
    /// The window has something to ask before it closes. Not before its first
    /// frame, so an app that is still starting just quits.
    ask_first: bool,
    /// Since when a quit waits for the window to take it up.
    put_off: Option<Instant>,
    /// The window has to be brought back for the question.
    show: bool,
    /// When the person last chose not to close after all.
    stayed: Option<Instant>,
    /// The window never asked, so it closes without.
    forced: bool,
}

#[derive(Debug, PartialEq)]
enum Answer {
    /// Quit now.
    Now,
    /// Not now: the window asks, and closes itself.
    Ask,
    /// Not now, and nothing more to ask.
    No,
}

impl Quit {
    /// `dialog`: a dialog of MarkCraft's is open (saving an untitled document, say).
    fn decide(&mut self, dialog: bool, now: Instant) -> Answer {
        if !self.ask_first {
            return Answer::Now;
        }
        if dialog || self.stayed.is_some_and(|t| now.duration_since(t) < JUST_ANSWERED) {
            return Answer::No;
        }
        if now.duration_since(*self.put_off.get_or_insert(now)) >= GIVE_UP {
            // (Nor may the last frame, drawn before it ends, ask now.)
            (self.put_off, self.show, self.forced) = (None, false, true);
            return Answer::Now;
        }
        self.show = true;
        Answer::Ask
    }
}

/// Typing, a paste or a command isn't in the document yet.
static WAITING: AtomicBool = AtomicBool::new(false);
/// How many times MarkCraft's code has run, and whether it's running now. A
/// quit that arrives meanwhile comes from inside one of its dialogs.
static RUNS: AtomicUsize = AtomicUsize::new(0);
static RUNNING: AtomicBool = AtomicBool::new(false);
/// A quit was asked for: the drafts have to be brought up to date.
static KEEP_DRAFTS: AtomicBool = AtomicBool::new(false);

/// Whether the window has something to ask before it closes, and whether some
/// input isn't in the document yet (then nobody knows until it is).
pub fn set_ask_first(ask: bool, waiting: bool) {
    QUIT.lock().unwrap().ask_first = ask || waiting;
    WAITING.store(waiting, Relaxed);
}

/// Marks MarkCraft's code as running until it's dropped.
pub struct Running;

pub fn running() -> Running {
    RUNS.fetch_add(1, Relaxed);
    RUNNING.store(true, Relaxed);
    Running
}

impl Drop for Running {
    fn drop(&mut self) {
        RUNNING.store(false, Relaxed);
    }
}

/// True once for each quit: the drafts should be written now.
pub fn take_keep_drafts() -> bool {
    #[cfg(test)]
    if !my_turn(false) {
        return false;
    }
    KEEP_DRAFTS.swap(false, Relaxed)
}

/// True once for each quit that needs the window brought back.
pub fn take_show() -> bool {
    std::mem::take(&mut QUIT.lock().unwrap().show)
}

/// True when a quit was put off: the window should close now, as if by its close button.
pub fn take_quit() -> bool {
    #[cfg(test)]
    if !my_turn(false) {
        return false;
    }
    QUIT.lock().unwrap().put_off.take().is_some()
}

/// Whether a quit was put off, and the window hasn't taken it up yet.
pub fn quit_waits() -> bool {
    #[cfg(test)]
    if !my_turn(false) {
        return false;
    }
    QUIT.lock().unwrap().put_off.is_some()
}

/// True once when a quit goes through without the window having asked: it is
/// certain, and what has to be done before the end is done now.
pub fn take_forced() -> bool {
    #[cfg(test)]
    if !my_turn(false) {
        return false;
    }
    std::mem::take(&mut QUIT.lock().unwrap().forced)
}

/// The person was asked, and the window stays open.
pub fn stayed() {
    QUIT.lock().unwrap().stayed = Some(Instant::now());
}

/// Tests run side by side, and one's quit isn't for another's window: whether
/// this test's thread has the turn, which it keeps to its end. `wait` for it.
#[cfg(test)]
fn my_turn(wait: bool) -> bool {
    static TURN: Mutex<()> = Mutex::new(());
    thread_local!(static MINE: std::cell::RefCell<Option<std::sync::MutexGuard<'static, ()>>> = const { std::cell::RefCell::new(None) });
    MINE.with_borrow_mut(|mine| {
        if wait && mine.is_none() {
            *mine = Some(TURN.lock().unwrap_or_else(|e| e.into_inner()));
        }
        mine.is_some()
    })
}

/// A quit that is put off, without the app delegate.
#[cfg(test)]
pub fn put_off_for_test() {
    my_turn(true);
    QUIT.lock().unwrap().put_off = Some(Instant::now());
}

#[cfg(test)]
pub fn forced_for_test() {
    my_turn(true);
    QUIT.lock().unwrap().forced = true;
}

#[cfg(test)]
pub fn keep_drafts_for_test() {
    my_turn(true);
    KEEP_DRAFTS.store(true, Relaxed);
}

/// `applicationShouldTerminate:` added to the app delegate.
extern "C-unwind" fn should_terminate(_this: &AnyObject, _cmd: Sel, app: *mut AnyObject) -> usize {
    const CANCEL: usize = 0;
    const NOW: usize = 1;
    if RUNNING.load(Relaxed) {
        quit_in_dialog();
        return CANCEL;
    }
    KEEP_DRAFTS.store(true, Relaxed);
    unsafe { take_in_input(app) };
    let answer = QUIT.lock().unwrap().decide(false, Instant::now());
    debug_log(&format!("applicationShouldTerminate: {answer:?}"));
    if answer == Answer::Now {
        if QUIT.lock().unwrap().forced {
            // One more frame, for the drafts and the line endings (see
            // `App::quit_asked`). The answer stands, whatever it brings.
            KEEP_DRAFTS.store(true, Relaxed);
            unsafe { draw(app) };
        }
        return NOW;
    }
    // Again, now with what the window has just taken in.
    KEEP_DRAFTS.store(true, Relaxed);
    bring_forward();
    CANCEL
}

/// A quit that arrives while one of MarkCraft's file dialogs is open. winit
/// can't be told to finish then, as it waits for us: it panics. So with nothing
/// unsaved MarkCraft ends here, the way AppKit does in the end. Otherwise it
/// returns, and the dialog and MarkCraft stay open.
fn quit_in_dialog() {
    KEEP_DRAFTS.store(true, Relaxed);
    let answer = QUIT.lock().unwrap().decide(true, Instant::now());
    debug_log(&format!("quit in a dialog: {answer:?}"));
    if answer == Answer::Now {
        std::process::exit(0);
    }
}

/// NSApplication's own `terminate:`.
static TERMINATE: OnceLock<objc2::runtime::Imp> = OnceLock::new();

/// In front of NSApplication's `terminate:`. With a dialog open AppKit would
/// first deliver what winit keeps for after it, and winit panics on that before
/// `applicationShouldTerminate:` is even asked. (Quit in the Dock and logging
/// out ask that directly.)
extern "C-unwind" fn terminate(this: &AnyObject, cmd: Sel, sender: *mut AnyObject) {
    if RUNNING.load(Relaxed) {
        return quit_in_dialog();
    }
    if let Some(&imp) = TERMINATE.get() {
        let original: extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) = unsafe { std::mem::transmute(imp) };
        original(this, cmd, sender);
    }
}

/// Runs the window's next frames right now, until all input it was sent is in
/// the document. A paste or a menu command takes two or three. A window that
/// isn't visible only writes the drafts, and its input stays waiting.
unsafe fn take_in_input(app: *mut AnyObject) {
    for _ in 0..5 {
        let before = RUNS.load(Relaxed);
        unsafe { draw(app) };
        if RUNS.load(Relaxed) == before {
            // It didn't run. Unless MarkCraft is still starting, put the quit
            // off until the window's own next frame.
            if before > 0 {
                set_ask_first(true, true);
            }
            return;
        }
        if !WAITING.load(Relaxed) {
            return;
        }
    }
}

/// An NSRect, which winit's `drawRect:` doesn't look at.
#[repr(C)]
struct NoRect([f64; 4]);

unsafe impl objc2::Encode for NoRect {
    const ENCODING: objc2::Encoding = {
        use objc2::Encoding::{Double, Struct};
        Struct("CGRect", &[Struct("CGPoint", &[Double, Double]), Struct("CGSize", &[Double, Double])])
    };
}

/// Has winit draw its window at once, as when macOS asks for it.
unsafe fn draw(app: *mut AnyObject) {
    unsafe {
        // Not by its class's name: AppKit puts a class of its own in front.
        let Some(winit_view) = AnyClass::get(c"WinitView") else { return };
        let windows: *mut AnyObject = msg_send![app, windows];
        let n: usize = msg_send![windows, count];
        for i in 0..n {
            let window: *mut AnyObject = msg_send![windows, objectAtIndex: i];
            let view: *mut AnyObject = msg_send![window, contentView];
            let is_winits: bool = msg_send![view, isKindOfClass: winit_view];
            if is_winits {
                let _: () = msg_send![view, drawRect: NoRect([0.0; 4])];
                return;
            }
        }
    }
}

/// Shows MarkCraft (even if hidden with Cmd+H), in front, and wakes the window.
fn bring_forward() {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let _: () = msg_send![app, unhide: std::ptr::null_mut::<AnyObject>()];
        let _: () = msg_send![app, activateIgnoringOtherApps: true];
    }
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

/// Runs when the app is about to finish launching: the delegate exists, and
/// AppKit hasn't delivered the files yet.
extern "C-unwind" fn will_finish_launching(_this: *mut AnyObject, _cmd: Sel, _note: *mut AnyObject) {
    unsafe {
        let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
        let delegate: *mut AnyObject = msg_send![app, delegate];
        if delegate.is_null() {
            return;
        }
        let cls: *const AnyClass = msg_send![delegate, class];
        let imp: objc2::runtime::Imp = std::mem::transmute(
            open_urls as extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, *mut AnyObject),
        );
        add_method(cls, sel!(application:openURLs:), imp, c"v@:@@");
        let imp: objc2::runtime::Imp =
            std::mem::transmute(should_terminate as extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize);
        add_method(cls, sel!(applicationShouldTerminate:), imp, c"Q@:@");
        if let Some(m) = class!(NSApplication).instance_method(sel!(terminate:)) {
            let imp: objc2::runtime::Imp =
                std::mem::transmute(terminate as extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject));
            let _ = TERMINATE.set(m.implementation());
            m.set_implementation(imp);
        }
    }
}

/// Adds a method to winit's app delegate. It isn't added when winit has one of
/// its own by then, and ours would never be called: that mustn't go unnoticed.
unsafe fn add_method(cls: *const AnyClass, name: Sel, imp: objc2::runtime::Imp, types: &CStr) {
    let added = unsafe { objc2::ffi::class_addMethod(cls as *mut AnyClass, name, imp, types.as_ptr()) };
    if !added.as_bool() {
        eprintln!("MarkCraft: winit now has its own {name}, so MarkCraft's isn't used (src/macos_open.rs)");
        debug_assert!(false, "winit now has its own {name}");
    }
}

/// Call once from `main`, before the window opens.
pub fn install() {
    let Some(mut builder) = ClassBuilder::new(c"MarkCraftLaunchObserver", NSObject::class()) else { return };
    unsafe {
        builder.add_method(
            sel!(willFinishLaunching:),
            will_finish_launching as extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject),
        );
    }
    let cls = builder.register();
    unsafe {
        let observer: *mut AnyObject = msg_send![cls, new];
        let center: *mut AnyObject = msg_send![class!(NSNotificationCenter), defaultCenter];
        let name: *mut AnyObject =
            msg_send![class!(NSString), stringWithUTF8String: c"NSApplicationWillFinishLaunchingNotification".as_ptr()];
        let _: () = msg_send![
            center,
            addObserver: observer,
            selector: sel!(willFinishLaunching:),
            name: name,
            object: std::ptr::null_mut::<AnyObject>()
        ];
    }
}

/// The app's bundle identifier when running as an installed .app, else None.
pub fn bundle_id() -> Option<String> {
    unsafe {
        let bundle: *mut AnyObject = msg_send![class!(NSBundle), mainBundle];
        let id: *mut AnyObject = msg_send![bundle, bundleIdentifier];
        if id.is_null() {
            return None;
        }
        let s: *const c_char = msg_send![id, UTF8String];
        (!s.is_null()).then(|| CStr::from_ptr(s).to_string_lossy().into_owned())
    }
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithCString(alloc: *const std::ffi::c_void, s: *const c_char, encoding: u32) -> *const std::ffi::c_void;
    fn CFRelease(cf: *const std::ffi::c_void);
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn LSSetDefaultRoleHandlerForContentType(
        content_type: *const std::ffi::c_void,
        role: u32,
        handler_bundle_id: *const std::ffi::c_void,
    ) -> i32;
}

/// Makes MarkCraft the app that opens Markdown files. Needs the installed .app.
pub fn make_default() -> Result<(), String> {
    let id = bundle_id().ok_or("Install MarkCraft from its disk image (into Applications) and open it from there first.")?;
    const UTF8: u32 = 0x0800_0100;
    const ALL_ROLES: u32 = 0xFFFF_FFFF;
    let id_c = std::ffi::CString::new(id).map_err(|e| e.to_string())?;
    let mut failures = Vec::new();
    for uti in ["net.daringfireball.markdown", "public.markdown"] {
        let uti_c = std::ffi::CString::new(uti).unwrap();
        unsafe {
            let cf_uti = CFStringCreateWithCString(std::ptr::null(), uti_c.as_ptr(), UTF8);
            let cf_id = CFStringCreateWithCString(std::ptr::null(), id_c.as_ptr(), UTF8);
            let status = LSSetDefaultRoleHandlerForContentType(cf_uti, ALL_ROLES, cf_id);
            CFRelease(cf_uti);
            CFRelease(cf_id);
            if status != 0 {
                failures.push(format!("{uti}: {status}"));
            }
        }
    }
    // One of the two type names is enough.
    if failures.len() == 2 { Err(format!("macOS refused ({})", failures.join(", "))) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quit(ask_first: bool) -> Quit {
        Quit { ask_first, put_off: None, show: false, stayed: None, forced: false }
    }

    #[test]
    fn quitting_with_nothing_to_ask_is_never_held_up() {
        let now = Instant::now();
        for dialog in [false, true] {
            let mut q = quit(false);
            q.stayed = Some(now);
            assert_eq!(q.decide(dialog, now), Answer::Now);
            assert!(!q.show && q.put_off.is_none());
        }
        // An app that is still starting hasn't said anything yet.
        assert!(!QUIT.lock().unwrap().ask_first);
    }

    #[test]
    fn quitting_with_unsaved_changes_brings_the_window_back_to_ask() {
        let now = Instant::now();
        let mut q = quit(true);
        assert_eq!(q.decide(false, now), Answer::Ask);
        assert!(q.show && q.put_off.is_some());
        // Once more before the window got to it: still one question.
        q.show = false;
        assert_eq!(q.decide(false, now + Duration::from_secs(1)), Answer::Ask);
        assert!(q.show);
        assert_eq!(q.put_off, Some(now));
    }

    #[test]
    fn a_quit_during_a_question_doesnt_ask_again() {
        let now = Instant::now();
        // In a save dialog.
        let mut q = quit(true);
        assert_eq!(q.decide(true, now), Answer::No);
        assert!(!q.show && q.put_off.is_none());
        // Sent while the question was open, so it arrives just after "Cancel".
        q.stayed = Some(now);
        assert_eq!(q.decide(false, now + Duration::from_millis(50)), Answer::No);
        assert!(!q.show && q.put_off.is_none());
        // A new one later asks again.
        assert_eq!(q.decide(false, now + JUST_ANSWERED), Answer::Ask);
    }

    #[test]
    fn a_window_that_never_asks_doesnt_block_quitting_for_ever() {
        let now = Instant::now();
        let mut q = quit(true);
        assert_eq!(q.decide(false, now), Answer::Ask);
        assert_eq!(q.decide(false, now + GIVE_UP - Duration::from_millis(1)), Answer::Ask);
        assert!(!q.forced);
        assert_eq!(q.decide(false, now + GIVE_UP), Answer::Now);
        assert!(q.forced && !q.show && q.put_off.is_none(), "its last frame doesn't ask");
        // One that did ask starts afresh, however long the answer took.
        q.put_off = None;
        assert_eq!(q.decide(false, now + GIVE_UP * 9), Answer::Ask);
    }
}
