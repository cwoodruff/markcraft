//! MarkCraft's own question and error boxes, which stop everything until they
//! are answered: `show_box` in place of rfd's `show`.
//!
//! On the Mac and Linux that is all. On Windows a box needs help:
//!
//! - Windows first shows a box once no message is waiting. While a box is open,
//!   winit answers each request to repaint MarkCraft's window by asking for
//!   another, so with a window that has just been restored that moment never
//!   came: the box was there, had the keyboard, and couldn't be seen. Now
//!   Windows itself answers those requests (`Running`).
//! - Someone who goes on typing mustn't answer a question they haven't seen
//!   ("n" is Don't Save). See `Keys`.
//! - MarkCraft's window owns the box, so it can't end up behind it.
//!
//! The same place, in front of winit's window procedure, hears that the person
//! signs out of Windows (`sign_out`). Nothing is asked then: the drafts are kept.
#![cfg_attr(not(windows), allow(dead_code))]

use std::cell::{Cell, RefCell};
use std::time::Duration;

/// Whether the person is signing out of Windows, or shutting it down.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SignOut {
    No,
    /// Windows asks whether it may. It can still be cancelled.
    Asked,
    /// It's certain, and MarkCraft is about to be ended.
    Certain,
}

thread_local! {
    static SIGN_OUT: Cell<SignOut> = const { Cell::new(SignOut::No) };
    /// Some input wasn't in the document yet when the last frame began.
    static WAITING: Cell<bool> = const { Cell::new(false) };
    /// See `typed_ahead`.
    static AHEAD: RefCell<String> = const { RefCell::new(String::new()) };
}

pub fn sign_out() -> SignOut {
    SIGN_OUT.get()
}

/// Told in every frame, by `App::logic`.
pub fn set_waiting(waiting: bool) {
    WAITING.set(waiting);
}

#[cfg(test)]
pub fn sign_out_for_test(how: SignOut) {
    SIGN_OUT.set(how);
}

/// What a key types that winit is still at work on. It comes to the document
/// later, the usual way; until then a draft has to have it.
pub fn typed_ahead() -> String {
    AHEAD.with_borrow(String::clone)
}

/// From the key's characters, as Windows gives them. Those that only do
/// something, such as Backspace, have nothing to keep.
fn set_typed_ahead(utf16: &[u16]) {
    let text = char::decode_utf16(utf16.iter().copied()).flatten();
    AHEAD.set(text.map(|c| if c == '\r' { '\n' } else { c }).filter(|&c| c == '\n' || !c.is_control()).collect());
}

#[cfg(test)]
pub fn typed_ahead_for_test(text: &str) {
    set_typed_ahead(&text.encode_utf16().collect::<Vec<_>>());
}

#[derive(Clone, Copy, PartialEq)]
enum Work {
    Nothing,
    /// winit handles a key. Part of that is a look at the next message, and
    /// that's when Windows can deliver the sign-out.
    Key,
    Frames,
}

/// Lets winit finish a key before anything else is taken in: it loses the
/// key's letter when it's given the next message in the middle of that.
struct Order {
    at: Cell<Work>,
    /// A sign-out came in the middle of something, and is dealt with after it.
    later: Cell<bool>,
}

impl Order {
    const fn new() -> Order {
        Order { at: Cell::new(Work::Nothing), later: Cell::new(false) }
    }

    /// `key` is winit's work on one; `sign_out` calls the function below.
    fn key<T>(&self, key: impl FnOnce() -> T, sign_out: impl FnOnce()) -> T {
        let before = self.at.replace(Work::Key);
        let result = key();
        self.at.set(before);
        if before == Work::Nothing && self.later.take() {
            sign_out();
        }
        result
    }

    /// `keys` hands winit all that were pressed. `frames` puts what winit has in
    /// the document and the drafts; it's told whether a key is unfinished.
    fn sign_out(&self, keys: impl Fn(), frames: impl Fn(bool)) {
        let before = self.at.get();
        loop {
            match before {
                Work::Nothing => keys(),
                Work::Key => self.later.set(true),
                Work::Frames => return self.later.set(true),
            }
            self.at.set(Work::Frames);
            frames(before == Work::Key);
            self.at.set(before);
            if before == Work::Key || !self.later.take() {
                return;
            }
        }
    }
}

/// How long a question is on screen, and how long nothing is typed, before a key can answer it.
const CALM: Duration = Duration::from_millis(500);

/// Which keys a box gets: none until it can be seen, and none that belong to
/// what the person was typing when it appeared.
#[derive(Default)]
struct Keys {
    /// When the box was first seen on screen.
    shown: Option<Duration>,
    /// The last key it didn't get.
    ignored: Option<Duration>,
    /// The person has turned to the box: from now on it gets every key.
    answering: bool,
}

impl Keys {
    /// Something happened at `now`, with the box on screen or not.
    fn seen(&mut self, visible: bool, now: Duration) {
        if visible {
            self.shown.get_or_insert(now);
        }
    }

    /// Whether the box gets a key pressed at `now`. `held`: it only repeats.
    fn count(&mut self, held: bool, now: Duration) -> bool {
        let calm = |since: Duration| now.saturating_sub(since) >= CALM;
        self.answering |= !held && self.shown.is_some_and(calm) && self.ignored.is_none_or(calm);
        if !self.answering {
            self.ignored = Some(now);
        }
        self.answering
    }
}

#[cfg(test)]
thread_local!(static BOXES: Cell<Option<usize>> = const { Cell::new(None) });

/// From now on this test's boxes are only counted, and answer Cancel. How
/// many there were since the last call.
#[cfg(test)]
pub fn count_boxes() -> usize {
    BOXES.replace(Some(0)).unwrap_or(0)
}

pub trait ShowBox {
    /// Shows the box and waits for the answer.
    fn show_box(self) -> rfd::MessageDialogResult;
}

impl ShowBox for rfd::MessageDialog {
    fn show_box(self) -> rfd::MessageDialogResult {
        #[cfg(test)]
        if let Some(n) = BOXES.get() {
            BOXES.set(Some(n + 1));
            return rfd::MessageDialogResult::Cancel;
        }
        #[cfg(windows)]
        return win::show(self);
        #[cfg(not(windows))]
        self.show()
    }
}

#[cfg(windows)]
pub use win::{Running, watch};

#[cfg(windows)]
mod win {
    use super::{Keys, Order, SIGN_OUT, SignOut, WAITING, set_typed_ahead};
    use eframe::egui;
    use eframe::wgpu::rwh;
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::OnceLock;
    use std::time::Instant;

    type Hwnd = *mut c_void;
    type WndProc = unsafe extern "system" fn(Hwnd, u32, usize, isize) -> isize;

    #[repr(C)]
    struct Msg {
        hwnd: Hwnd,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
    }

    const WM_NULL: u32 = 0;
    const WM_PAINT: u32 = 0x000F;
    const WM_QUERYENDSESSION: u32 = 0x0011;
    const WM_QUIT: u32 = 0x0012;
    const WM_ENDSESSION: u32 = 0x0016;
    const WM_KEYFIRST: u32 = 0x0100;
    const WM_KEYDOWN: u32 = 0x0100;
    const WM_CHAR: u32 = 0x0102;
    const WM_DEADCHAR: u32 = 0x0103;
    const WM_KEYUP: u32 = 0x0101;
    const WM_SYSKEYUP: u32 = 0x0105;
    const WM_KEYLAST: u32 = 0x0109;
    const WM_LBUTTONDOWN: u32 = 0x0201;
    const PM_NOREMOVE: u32 = 0;
    const PM_REMOVE: u32 = 1;
    const SW_SHOWNOACTIVATE: i32 = 4;
    const SW_SHOWMINNOACTIVE: i32 = 7;
    const RDW_INTERNALPAINT: u32 = 2;
    const WPF_RESTORETOMAXIMIZED: u32 = 2;
    const GWLP_WNDPROC: i32 = -4;
    const GA_ROOT: u32 = 2;
    const WH_GETMESSAGE: i32 = 3;

    #[repr(C)]
    struct Placement {
        length: u32,
        flags: u32,
        show: u32,
        min: [i32; 2],
        max: [i32; 2],
        normal: [i32; 4],
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CallNextHookEx(hook: *mut c_void, code: i32, wparam: usize, lparam: isize) -> isize;
        fn CallWindowProcW(proc: isize, hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
        fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn GetAncestor(hwnd: Hwnd, what: u32) -> Hwnd;
        fn GetClassNameW(hwnd: Hwnd, name: *mut u16, len: i32) -> i32;
        fn GetWindowPlacement(hwnd: Hwnd, placement: *mut Placement) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, first: u32, last: u32, how: u32) -> i32;
        fn PostQuitMessage(code: i32);
        fn RedrawWindow(hwnd: Hwnd, rect: *const c_void, region: *mut c_void, how: u32) -> i32;
        fn SetWindowLongPtrW(hwnd: Hwnd, what: i32, value: isize) -> isize;
        fn SetWindowPlacement(hwnd: Hwnd, placement: *const Placement) -> i32;
        fn SetWindowsHookExW(what: i32, hook: unsafe extern "system" fn(i32, usize, isize) -> isize, module: *mut c_void, thread: u32) -> *mut c_void;
        fn ShowWindow(hwnd: Hwnd, how: i32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn UnhookWindowsHookEx(hook: *mut c_void) -> i32;
    }
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    /// winit's own window procedure, once ours is in front of it.
    static WINITS: OnceLock<isize> = OnceLock::new();

    thread_local! {
        static WINDOW: Cell<Hwnd> = const { Cell::new(null_mut()) };
        static RUNNING: Cell<bool> = const { Cell::new(false) };
        /// A repaint was asked for while MarkCraft's code ran.
        static SKIPPED: Cell<bool> = const { Cell::new(false) };
        /// `take_in` is at work.
        static TAKING_IN: Cell<bool> = const { Cell::new(false) };
        static ORDER: Order = const { Order::new() };
        /// The characters winit was given for the last key.
        static CHARS: RefCell<Vec<u16>> = const { RefCell::new(Vec::new()) };
        static KEYS: RefCell<Option<(Instant, Keys)>> = const { RefCell::new(None) };
    }

    /// Marks MarkCraft's code as running until it's dropped. A request to repaint
    /// the window can then only come through a box that is open.
    pub struct Running(egui::Context);

    impl Running {
        pub fn new(ctx: &egui::Context) -> Running {
            RUNNING.set(true);
            Running(ctx.clone())
        }
    }

    impl Drop for Running {
        fn drop(&mut self) {
            RUNNING.set(false);
            if SKIPPED.take() {
                self.0.request_repaint();
            }
        }
    }

    /// Call once, with MarkCraft's window.
    pub fn watch(window: &impl rwh::HasWindowHandle) {
        let Ok(rwh::RawWindowHandle::Win32(h)) = window.window_handle().map(|h| h.as_raw()) else { return };
        let hwnd = h.hwnd.get() as Hwnd;
        WINDOW.set(hwnd);
        // SAFETY: the window is this thread's, and `repaint` passes on what it doesn't answer.
        let before = unsafe { SetWindowLongPtrW(hwnd, GWLP_WNDPROC, repaint as WndProc as isize) };
        let _ = WINITS.set(before);
    }

    unsafe extern "system" fn repaint(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize {
        if message == WM_PAINT && RUNNING.get() {
            SKIPPED.set(true);
            // SAFETY: the message is passed on as it came.
            return unsafe { DefWindowProcW(hwnd, message, wparam, lparam) };
        }
        match message {
            // Always yes, and no question: the drafts have what isn't saved.
            WM_QUERYENDSESSION => {
                if !RUNNING.get() {
                    SIGN_OUT.set(SignOut::Asked);
                    take_in(hwnd);
                }
                return 1;
            }
            WM_ENDSESSION => {
                SIGN_OUT.set(if wparam != 0 { SignOut::Certain } else { SignOut::No });
                if wparam == 0 {
                    ORDER.with(|o| o.later.set(false));
                    // Commands that waited can run now.
                    // SAFETY: only asks for a repaint.
                    unsafe { RedrawWindow(hwnd, std::ptr::null(), null_mut(), RDW_INTERNALPAINT) };
                } else if !RUNNING.get() {
                    take_in(hwnd);
                }
                return 0;
            }
            // Someone is at work in the window, so nobody is signing out (any more).
            WM_KEYDOWN | WM_LBUTTONDOWN if !TAKING_IN.get() => SIGN_OUT.set(SignOut::No),
            _ => {}
        }
        // SAFETY: the message is passed on as it came.
        let winits = || unsafe { to_winit(hwnd, message, wparam, lparam) };
        if !(WM_KEYFIRST..=WM_KEYLAST).contains(&message) {
            return winits();
        }
        CHARS.with_borrow_mut(|c| match message {
            WM_CHAR => c.extend(u16::try_from(wparam)),
            _ => c.clear(),
        });
        ORDER.with(|o| o.key(winits, || take_in(hwnd)))
    }

    unsafe fn to_winit(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize {
        // Not set only while `watch` is still putting this in place.
        // SAFETY: as above, and `before` is what Windows gave us to call.
        match WINITS.get() {
            Some(&before) => unsafe { CallWindowProcW(before, hwnd, message, wparam, lparam) },
            None => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
        }
    }

    /// Runs the window's next frames right now, until all that was typed is in
    /// the document, and the document in its draft (`App::logic` writes those,
    /// at the start of a frame). Never while MarkCraft's code runs. In the middle
    /// of a key only the draft gets that key's letter now, and the rest is taken
    /// in as soon as winit has finished the key.
    fn take_in(hwnd: Hwnd) {
        let before = TAKING_IN.replace(true);
        ORDER.with(|o| o.sign_out(|| take_keys(hwnd), |unfinished| run_frames(hwnd, unfinished)));
        TAKING_IN.set(before);
    }

    /// Windows delivers a sign-out before keys that were pressed earlier.
    /// (Without those pressed with Alt, which can open a menu.)
    fn take_keys(hwnd: Hwnd) {
        // SAFETY: the window is this thread's, and winit isn't at work (see
        // `Order`). Keys go the way they always do.
        unsafe {
            let mut msg: Msg = std::mem::zeroed();
            for _ in 0..1000 {
                if PeekMessageW(&mut msg, hwnd, WM_KEYDOWN, WM_DEADCHAR, PM_REMOVE) == 0 {
                    break;
                }
                if msg.message == WM_QUIT {
                    PostQuitMessage(msg.wparam as i32);
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }

    fn run_frames(hwnd: Hwnd, unfinished: bool) {
        // SAFETY: the window is this thread's, and winit draws no other frame now.
        unsafe {
            if unfinished {
                let mut chars = CHARS.with_borrow(Vec::clone);
                // The next one is this key's too: Windows makes a key's
                // characters when it's taken. It stays for winit.
                let mut msg: Msg = std::mem::zeroed();
                if PeekMessageW(&mut msg, hwnd, WM_CHAR, WM_CHAR, PM_NOREMOVE) != 0 && msg.message == WM_CHAR {
                    chars.extend(u16::try_from(msg.wparam));
                }
                set_typed_ahead(&chars);
            }
            let frames = || {
                for n in 1..=5 {
                    to_winit(hwnd, WM_PAINT, 0, 0);
                    if n > 1 && !WAITING.get() {
                        break;
                    }
                }
            };
            frames();
            // A minimized window takes nothing in.
            if WAITING.get() && IsIconic(hwnd) != 0 {
                let mut before: Placement = std::mem::zeroed();
                before.length = size_of::<Placement>() as u32;
                let known = GetWindowPlacement(hwnd, &mut before) != 0;
                ShowWindow(hwnd, SW_SHOWNOACTIVATE);
                frames();
                ShowWindow(hwnd, SW_SHOWMINNOACTIVE);
                // That forgets that it was maximized before.
                if known && before.flags & WPF_RESTORETOMAXIMIZED != 0 {
                    SetWindowPlacement(hwnd, &before);
                }
            }
            set_typed_ahead(&[]);
        }
    }

    /// Sees each message this thread takes while a box is open.
    unsafe extern "system" fn message(code: i32, wparam: usize, lparam: isize) -> isize {
        if code >= 0 {
            // SAFETY: Windows passes a message we may change.
            let msg = unsafe { &mut *(lparam as *mut Msg) };
            if !box_gets(msg) {
                msg.message = WM_NULL;
            }
        }
        // SAFETY: passed on as it came.
        unsafe { CallNextHookEx(null_mut(), code, wparam, lparam) }
    }

    fn box_gets(msg: &Msg) -> bool {
        // SAFETY: these only look, and accept windows that are gone.
        let (is_box, visible) = unsafe {
            let root = GetAncestor(msg.hwnd, GA_ROOT);
            let mut name = [0u16; 16];
            let n = GetClassNameW(root, name.as_mut_ptr(), name.len() as i32).max(0) as usize;
            (name[..n].iter().copied().eq("#32770".encode_utf16()), IsWindowVisible(root) != 0)
        };
        if !is_box {
            return true;
        }
        KEYS.with_borrow_mut(|k| {
            let Some((since, keys)) = k else { return true };
            let now = since.elapsed();
            keys.seen(visible, now);
            match msg.message {
                WM_KEYUP | WM_SYSKEYUP => keys.answering,
                WM_KEYFIRST..=WM_KEYLAST => keys.count(msg.lparam & (1 << 30) != 0, now),
                _ => true,
            }
        })
    }

    /// MarkCraft's window, as rfd takes it.
    struct Owner(rwh::Win32WindowHandle);

    impl rwh::HasWindowHandle for Owner {
        fn window_handle(&self) -> Result<rwh::WindowHandle<'_>, rwh::HandleError> {
            // SAFETY: MarkCraft's window outlives the boxes it shows.
            Ok(unsafe { rwh::WindowHandle::borrow_raw(self.0.into()) })
        }
    }

    impl rwh::HasDisplayHandle for Owner {
        fn display_handle(&self) -> Result<rwh::DisplayHandle<'_>, rwh::HandleError> {
            Ok(rwh::DisplayHandle::windows())
        }
    }

    pub fn show(mut dialog: rfd::MessageDialog) -> rfd::MessageDialogResult {
        // Signing out isn't held up by a question.
        if SIGN_OUT.get() != SignOut::No {
            return rfd::MessageDialogResult::Cancel;
        }
        // A box would be minimized along with its owner.
        let window = WINDOW.get();
        // SAFETY: only looks at the window.
        if unsafe { IsIconic(window) } == 0 {
            if let Some(h) = std::num::NonZeroIsize::new(window as isize) {
                dialog = dialog.set_parent(&Owner(rwh::Win32WindowHandle::new(h)));
            }
        }
        KEYS.set(Some((Instant::now(), Keys::default())));
        // SAFETY: a hook for this thread only, taken away again below.
        let hook = unsafe { SetWindowsHookExW(WH_GETMESSAGE, message, null_mut(), GetCurrentThreadId()) };
        let answer = dialog.show();
        // SAFETY: the hook made above.
        unsafe { UnhookWindowsHookEx(hook) };
        KEYS.set(None);
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// winit's window procedure as far as keys go (its keyboard.rs), and a
    /// queue of messages. Windows asks to sign out at one look at it, and says
    /// that it's certain at a later one.
    struct Winit {
        order: Order,
        queue: RefCell<std::collections::VecDeque<Message>>,
        /// The characters of a key that waits for more.
        key: RefCell<Option<Vec<u16>>>,
        chars: RefCell<Vec<u16>>,
        document: RefCell<String>,
        /// The keys taken from the queue so far.
        typed: RefCell<Vec<Vec<u16>>>,
        /// For each answer to Windows: what the drafts had, and `typed`.
        answers: RefCell<Vec<(String, Vec<Vec<u16>>)>>,
        looks: Cell<usize>,
        asks: [usize; 2],
    }

    #[derive(Clone)]
    enum Message {
        Down(Vec<u16>),
        Char(u16),
    }

    impl Winit {
        /// Looks at the next message, which delivers the sign-out first.
        fn look(&self) -> Option<Message> {
            self.looks.set(self.looks.get() + 1);
            if self.asks.contains(&self.looks.get()) {
                let draft = RefCell::default();
                self.sign_out(&draft);
                self.answers.borrow_mut().push((draft.take(), self.typed.borrow().clone()));
            }
            self.queue.borrow().front().cloned()
        }

        fn sign_out(&self, draft: &RefCell<String>) {
            let keys = || while self.take() {};
            let frames = |unfinished: bool| {
                let mut chars = self.chars.borrow().clone();
                if let Some(Message::Char(c)) = self.queue.borrow().front() {
                    chars.push(*c);
                }
                set_typed_ahead(if unfinished { &chars } else { &[] });
                draft.replace(self.document.borrow().clone() + &typed_ahead());
                set_typed_ahead(&[]);
            };
            self.order.sign_out(keys, frames);
        }

        fn take(&self) -> bool {
            self.look();
            let Some(message) = self.queue.borrow_mut().pop_front() else { return false };
            if let Message::Down(chars) = &message {
                self.typed.borrow_mut().push(chars.clone());
                chars.iter().rev().for_each(|&c| self.queue.borrow_mut().push_front(Message::Char(c)));
            }
            match message {
                Message::Down(_) => self.chars.borrow_mut().clear(),
                Message::Char(c) => self.chars.borrow_mut().push(c),
            }
            self.order.key(|| self.handle(message), || self.sign_out(&RefCell::default()));
            true
        }

        fn handle(&self, message: Message) {
            match message {
                Message::Down(_) => {
                    let more = matches!(self.look(), Some(Message::Char(_)));
                    self.key.replace(more.then(Vec::new));
                }
                Message::Char(c) => {
                    let Some(()) = self.key.borrow_mut().as_mut().map(|k| k.push(c)) else { return };
                    if !matches!(self.look(), Some(Message::Char(_))) {
                        let chars = self.key.take().unwrap_or_default();
                        self.document.borrow_mut().push_str(&String::from_utf16_lossy(&chars));
                    }
                }
            }
        }
    }

    #[test]
    fn a_sign_out_in_the_middle_of_a_key_loses_and_doubles_nothing() {
        let mut wrong = Vec::new();
        // One key can type several characters, or one that takes two units.
        for keys in [&["a", "z", "z", "b"][..], &["a", "\u{1F600}", "b"], &["´x", "é", "", "a"]] {
            let all = keys.concat();
            for asks in (1..30).flat_map(|a| (a..30).map(move |b| [a, b])) {
                let w = Winit {
                    order: Order::new(),
                    queue: RefCell::new(keys.iter().map(|k| Message::Down(k.encode_utf16().collect())).collect()),
                    key: RefCell::default(),
                    chars: RefCell::default(),
                    document: RefCell::default(),
                    typed: RefCell::default(),
                    answers: RefCell::default(),
                    looks: Cell::new(0),
                    asks,
                };
                while w.take() {
                    if !w.answers.borrow().is_empty() && !w.queue.borrow().is_empty() {
                        wrong.push(format!("{keys:?}, {asks:?}: keys still wait after the one that was at work"));
                    }
                }
                if *w.document.borrow() != all {
                    wrong.push(format!("{keys:?}, {asks:?}: the document has {:?}", w.document.borrow()));
                }
                for (draft, typed) in w.answers.take() {
                    // Of a key that types two, the second can't be seen before winit has the first.
                    let short = typed.last().map_or(0, |k| k.len().saturating_sub(1));
                    let typed = typed.concat();
                    let is = |n: usize| draft == char::decode_utf16(typed[..typed.len() - n].iter().copied()).flatten().collect::<String>();
                    if !is(0) && !(short > 0 && is(short)) {
                        wrong.push(format!("{keys:?}, {asks:?}: the draft has {draft:?} of {:?}", String::from_utf16_lossy(&typed)));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[test]
    fn a_box_that_cant_be_seen_gets_no_key() {
        let mut k = Keys::default();
        k.seen(false, ms(0));
        for t in [10, 600, 9000] {
            assert!(!k.count(false, ms(t)), "at {t} ms");
        }
        // Not straight after it appears either.
        k.seen(true, ms(9600));
        assert!(!k.count(false, ms(9700)));
        assert!(k.count(false, ms(10_200)));
    }

    #[test]
    fn typing_that_goes_on_doesnt_answer_a_question() {
        let mut k = Keys::default();
        k.seen(true, ms(0));
        for t in (100..3000).step_by(200) {
            assert!(!k.count(false, ms(t)), "at {t} ms");
        }
        // A key held down all the while neither.
        assert!(!k.count(true, ms(3600)));
        // After a pause, every key: Tab, Tab, Enter.
        for t in [4200, 4250, 4300] {
            assert!(k.count(false, ms(t)), "at {t} ms");
        }
        assert!(k.count(true, ms(4310)));
    }

    #[test]
    fn a_question_that_is_waiting_gets_the_first_key() {
        let mut k = Keys::default();
        k.seen(true, ms(0));
        k.seen(true, ms(4000));
        assert!(k.count(false, ms(4001)));
    }
}
