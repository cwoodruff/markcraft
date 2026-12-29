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
use std::collections::VecDeque;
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

/// What was typed that winit hasn't passed on yet: a key it's still at work on,
/// and those behind it. It comes to the document later, the usual way; until
/// then a draft has to have it.
pub fn typed_ahead() -> String {
    AHEAD.with_borrow(String::clone)
}

#[cfg(test)]
pub fn typed_ahead_for_test(text: &str) {
    AHEAD.set(typed(&text.encode_utf16().map(|c| (WM_CHAR, c.into())).collect::<Vec<_>>()));
}

const WM_KEYDOWN: u32 = 0x0100;
const WM_KEYUP: u32 = 0x0101;
const WM_CHAR: u32 = 0x0102;
const WM_DEADCHAR: u32 = 0x0103;

/// The text of these messages (what and wparam). An arrow key, say, isn't
/// followed: what comes after it can be in the wrong place, but isn't missing.
fn typed(keys: &[(u32, usize)]) -> String {
    let chars = keys.iter().filter(|k| k.0 == WM_CHAR).filter_map(|k| u16::try_from(k.1).ok());
    let text = char::decode_utf16(chars).flatten();
    text.map(|c| if c == '\r' { '\n' } else { c }).filter(|&c| c == '\n' || !c.is_control()).collect()
}

type KeyState = [u8; 256];

/// A key's message, and which keys were down when it was taken.
#[derive(Clone)]
struct Key {
    message: u32,
    wparam: usize,
    lparam: isize,
    state: KeyState,
}

/// Whether what's typed with these keys down is a shortcut's: Ctrl+Space, for
/// one, has a character too. AltGr counts as Ctrl and Alt.
fn is_shortcut(state: &KeyState) -> bool {
    let down = |key: usize| state[key] & 0x80 != 0;
    down(0x11) && !down(0x12)
}

/// Windows' queue of messages for the window, as far as keys go.
trait Queue {
    /// Takes the next one out. (Its `state` isn't filled in.)
    fn take(&self) -> Option<Key>;
    /// Puts one behind those put before, and before any the person presses.
    fn post(&self, key: &Key) -> bool;
    /// Makes a key's characters, which come next.
    fn translate(&self, key: &Key);
    fn dispatch(&self, key: &Key);
    fn state(&self) -> KeyState;
    fn set_state(&self, state: &KeyState);
}

/// The keys that were taken out only to read them, and are in the queue again.
/// They have their characters already, and need the state they had.
struct PutBack(RefCell<VecDeque<Key>>);

impl PutBack {
    /// No more than this at once, but always all that were put back.
    const MOST: usize = 1000;

    const fn new() -> PutBack {
        PutBack(RefCell::new(VecDeque::new()))
    }

    fn next(&self, queue: &impl Queue) -> Option<Key> {
        let Some(mut key) = queue.take() else {
            // Nothing is left of what was put back either.
            self.0.borrow_mut().clear();
            return None;
        };
        let again = self.0.borrow_mut().pop_front_if(|b| (b.message, b.wparam, b.lparam) == (key.message, key.wparam, key.lparam));
        if let Some(again) = again {
            queue.set_state(&again.state);
            return Some(again);
        }
        queue.translate(&key);
        key.state = queue.state();
        Some(key)
    }

    /// Hands winit all that were pressed.
    fn hand_over(&self, queue: &impl Queue) {
        let mut n = 0;
        while n < Self::MOST || !self.0.borrow().is_empty() {
            let Some(key) = self.next(queue) else { break };
            queue.dispatch(&key);
            n += 1;
        }
    }

    /// What `current`, the key winit is at work on, and those behind it type.
    /// They all stay in the queue, in their order.
    fn read(&self, queue: &impl Queue, current: &[(u32, usize)]) -> String {
        let before = queue.state();
        let mut keys = Vec::new();
        while keys.len() < Self::MOST || !self.0.borrow().is_empty() {
            let Some(key) = self.next(queue) else { break };
            keys.push(key);
        }
        queue.set_state(&before);
        let current = current.iter().map(|&k| (k, &before));
        let all = current.chain(keys.iter().map(|k| ((k.message, k.wparam), &k.state)));
        let text = typed(&all.filter(|(_, state)| !is_shortcut(state)).map(|(k, _)| k).collect::<Vec<_>>());
        for key in keys {
            if queue.post(&key) {
                self.0.borrow_mut().push_back(key);
            }
        }
        text
    }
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
    use super::{AHEAD, Key, KeyState, Keys, Order, PutBack, Queue, SIGN_OUT, SignOut, WAITING, WM_CHAR, WM_DEADCHAR, WM_KEYDOWN, WM_KEYUP};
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
    const WM_SYSKEYUP: u32 = 0x0105;
    const WM_KEYLAST: u32 = 0x0109;
    const WM_LBUTTONDOWN: u32 = 0x0201;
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
        fn GetKeyboardState(state: *mut u8) -> i32;
        fn GetWindowPlacement(hwnd: Hwnd, placement: *mut Placement) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn PeekMessageW(msg: *mut Msg, hwnd: Hwnd, first: u32, last: u32, how: u32) -> i32;
        fn PostMessageW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> i32;
        fn PostQuitMessage(code: i32);
        fn RedrawWindow(hwnd: Hwnd, rect: *const c_void, region: *mut c_void, how: u32) -> i32;
        fn SetKeyboardState(state: *const u8) -> i32;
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
        static PUT_BACK: PutBack = const { PutBack::new() };
        /// What winit was given for the last key: the key, then its characters.
        static CURRENT: RefCell<Vec<(u32, usize)>> = const { RefCell::new(Vec::new()) };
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
        CURRENT.with_borrow_mut(|c| {
            if !matches!(message, WM_CHAR | WM_DEADCHAR) {
                c.clear();
            }
            c.push((message, wparam));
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
    /// of a key only the draft gets what was typed now, and the document as soon
    /// as winit has finished the key.
    fn take_in(hwnd: Hwnd) {
        let before = TAKING_IN.replace(true);
        ORDER.with(|o| o.sign_out(|| PUT_BACK.with(|p| p.hand_over(&Waiting(hwnd))), |unfinished| run_frames(hwnd, unfinished)));
        TAKING_IN.set(before);
    }

    /// The keys waiting for the window: Windows delivers a sign-out before them.
    /// (Without those pressed with Alt, which can open a menu.)
    struct Waiting(Hwnd);

    impl Waiting {
        fn msg(&self, key: &Key) -> Msg {
            Msg { hwnd: self.0, message: key.message, wparam: key.wparam, lparam: key.lparam, time: 0, pt: [0; 2] }
        }
    }

    // SAFETY, for all of these: the window is this thread's, and what they're
    // given is as large as they take it to be.
    impl Queue for Waiting {
        fn take(&self) -> Option<Key> {
            let mut msg = self.msg(&Key { message: WM_NULL, wparam: 0, lparam: 0, state: [0; 256] });
            if unsafe { PeekMessageW(&mut msg, self.0, WM_KEYDOWN, WM_DEADCHAR, PM_REMOVE) } == 0 {
                return None;
            }
            if msg.message == WM_QUIT {
                unsafe { PostQuitMessage(msg.wparam as i32) };
                return None;
            }
            Some(Key { message: msg.message, wparam: msg.wparam, lparam: msg.lparam, state: [0; 256] })
        }

        fn post(&self, key: &Key) -> bool {
            unsafe { PostMessageW(self.0, key.message, key.wparam, key.lparam) != 0 }
        }

        fn translate(&self, key: &Key) {
            unsafe { TranslateMessage(&self.msg(key)) };
        }

        fn dispatch(&self, key: &Key) {
            unsafe { DispatchMessageW(&self.msg(key)) };
        }

        fn state(&self) -> KeyState {
            let mut state = [0; 256];
            unsafe { GetKeyboardState(state.as_mut_ptr()) };
            state
        }

        fn set_state(&self, state: &KeyState) {
            unsafe { SetKeyboardState(state.as_ptr()) };
        }
    }

    fn run_frames(hwnd: Hwnd, unfinished: bool) {
        // SAFETY: the window is this thread's, and winit draws no other frame now.
        unsafe {
            // Cancelled meanwhile: the next frame comes as always.
            if SIGN_OUT.get() == SignOut::No {
                RedrawWindow(hwnd, std::ptr::null(), null_mut(), RDW_INTERNALPAINT);
                return;
            }
            if unfinished {
                let current = CURRENT.with_borrow(Vec::clone);
                AHEAD.set(PUT_BACK.with(|p| p.read(&Waiting(hwnd), &current)));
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
            AHEAD.set(String::new());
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

    /// winit's window procedure as far as keys go (its keyboard.rs), and
    /// Windows' queue, which gives what was posted before what was pressed.
    /// Windows asks to sign out at one look at it, and says that it's certain at
    /// a later one, once it has its answer.
    struct Winit {
        order: Order,
        put_back: PutBack,
        current: RefCell<Vec<(u32, usize)>>,
        posted: RefCell<VecDeque<Key>>,
        pressed: RefCell<VecDeque<Key>>,
        /// What each key types; a key's `lparam` is its place here.
        texts: Vec<Vec<u16>>,
        state: Cell<KeyState>,
        /// The characters of a key that waits for more.
        key: RefCell<Option<Vec<u16>>>,
        document: RefCell<String>,
        /// What the drafts had at each answer to Windows.
        answers: RefCell<Vec<String>>,
        looks: Cell<usize>,
        asks: [usize; 2],
        /// How many of those have come.
        asked: Cell<usize>,
    }

    const CTRL: usize = 0x11;
    const NEVER: [usize; 2] = [usize::MAX; 2];

    impl Winit {
        fn new(keys: &[(usize, &str)], asks: [usize; 2]) -> Winit {
            let key = |message, wparam, i: usize| Key { message, wparam, lparam: i as isize, state: [0; 256] };
            // Ctrl stays down for the key after it.
            let mut pressed = VecDeque::new();
            for (i, &(vk, _)) in keys.iter().enumerate() {
                pressed.push_back(key(WM_KEYDOWN, vk, i));
                if vk != CTRL {
                    pressed.push_back(key(WM_KEYUP, vk, i));
                }
                if i > 0 && keys[i - 1].0 == CTRL {
                    pressed.push_back(key(WM_KEYUP, CTRL, i - 1));
                }
            }
            Winit {
                order: Order::new(),
                put_back: PutBack::new(),
                current: RefCell::default(),
                posted: RefCell::default(),
                pressed: RefCell::new(pressed),
                texts: keys.iter().map(|k| k.1.encode_utf16().collect()).collect(),
                state: Cell::new([0; 256]),
                key: RefCell::default(),
                document: RefCell::default(),
                answers: RefCell::default(),
                looks: Cell::new(0),
                asks,
                asked: Cell::new(0),
            }
        }

        /// Looks at the next message, which delivers the sign-out first.
        fn look(&self) -> Option<u32> {
            self.looks.set(self.looks.get() + 1);
            let asked = self.asked.get();
            if asked == self.answers.borrow().len() && self.asks.get(asked).is_some_and(|&a| a <= self.looks.get()) {
                self.asked.set(asked + 1);
                let draft = RefCell::default();
                self.sign_out(&draft);
                self.answers.borrow_mut().push(draft.take());
            }
            self.posted.borrow().front().or(self.pressed.borrow().front()).map(|k| k.message)
        }

        fn sign_out(&self, draft: &RefCell<String>) {
            let frames = |unfinished: bool| {
                let ahead = if unfinished { self.put_back.read(self, &self.current.borrow().clone()) } else { String::new() };
                draft.replace(self.document.borrow().clone() + &ahead);
            };
            self.order.sign_out(|| self.put_back.hand_over(self), frames);
        }

        /// All that waits, the way winit's own loop takes it.
        fn run(&self) {
            while let Some(key) = self.take() {
                self.translate(&key);
                self.dispatch(&key);
                let waits = self.posted.borrow().len() + self.pressed.borrow().len();
                assert!(self.answers.borrow().is_empty() || waits == 0, "{:?}: keys still wait after the one at work", self.asks);
            }
        }

        fn handle(&self, message: u32, wparam: usize) {
            match message {
                WM_KEYDOWN => {
                    let more = self.look() == Some(WM_CHAR);
                    self.key.replace(more.then(Vec::new));
                }
                WM_CHAR => {
                    let Some(()) = self.key.borrow_mut().as_mut().map(|k| k.push(wparam as u16)) else { return };
                    if self.look() != Some(WM_CHAR) {
                        let text = String::from_utf16_lossy(&self.key.take().unwrap_or_default());
                        let ctrl = self.state.get()[CTRL] != 0;
                        self.document.borrow_mut().push_str(if ctrl { "<shortcut>" } else { &text });
                    }
                }
                _ => {
                    self.look();
                }
            }
        }
    }

    impl Queue for Winit {
        fn take(&self) -> Option<Key> {
            self.look();
            let posted = self.posted.borrow_mut().pop_front();
            posted.or_else(|| {
                let key = self.pressed.borrow_mut().pop_front()?;
                let mut state = self.state.get();
                state[key.wparam] = u8::from(key.message == WM_KEYDOWN) << 7;
                self.state.set(state);
                Some(key)
            })
        }

        fn post(&self, key: &Key) -> bool {
            self.posted.borrow_mut().push_back(Key { state: [0; 256], ..key.clone() });
            true
        }

        fn translate(&self, key: &Key) {
            if key.message == WM_KEYDOWN {
                for &c in &self.texts[key.lparam as usize] {
                    self.post(&Key { message: WM_CHAR, wparam: c.into(), ..key.clone() });
                }
            }
        }

        fn dispatch(&self, key: &Key) {
            if key.message != WM_CHAR {
                self.current.borrow_mut().clear();
            }
            self.current.borrow_mut().push((key.message, key.wparam));
            self.order.key(|| self.handle(key.message, key.wparam), || self.sign_out(&RefCell::default()));
        }

        fn state(&self) -> KeyState {
            self.state.get()
        }

        fn set_state(&self, state: &KeyState) {
            self.state.set(*state);
        }
    }

    #[test]
    fn a_sign_out_in_the_middle_of_a_key_loses_and_doubles_nothing() {
        const LETTER: usize = 0x41;
        let letters = |t: &[&'static str]| t.iter().map(|&t| (LETTER, t)).collect::<Vec<_>>();
        let mut wrong = Vec::new();
        for (keys, document, draft) in [
            (letters(&["a", "b", "c", "d"]), "abcd", "abcd"),
            (letters(&["a", "z", "z", "b"]), "azzb", "azzb"),
            // One key can type several characters, or one that takes two units.
            (letters(&["a", "\u{1F600}", "b", "\u{1F600}"]), "a\u{1F600}b\u{1F600}", "a\u{1F600}b\u{1F600}"),
            (letters(&["´x", "é", "a"]), "´xéa", "´xéa"),
            // What a shortcut does isn't in the draft, but all that's typed is.
            (vec![(LETTER, "a"), (CTRL, ""), (LETTER, "\u{13}"), (LETTER, "b")], "a<shortcut>b", "ab"),
        ] {
            for asks in (1..60).flat_map(|a| (a..60).map(move |b| [a, b])) {
                let w = Winit::new(&keys, asks);
                w.run();
                if *w.document.borrow() != document {
                    wrong.push(format!("{asks:?}: the document has {:?}, not {document:?}", w.document.borrow()));
                }
                if w.state.get() != [0; 256] {
                    wrong.push(format!("{document:?}, {asks:?}: a key stays down"));
                }
                for has in w.answers.take() {
                    if has.replace("<shortcut>", "") != draft {
                        wrong.push(format!("{asks:?}: the draft has {has:?} of {document:?}"));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{} wrong: {:#?}", wrong.len(), &wrong[..wrong.len().min(12)]);
    }

    #[test]
    fn what_unfinished_keys_type_goes_on_after_a_key_that_does_something_else() {
        let (down, up, chr, dead) = (WM_KEYDOWN, WM_KEYUP, WM_CHAR, WM_DEADCHAR);
        let (a, b) = ([(down, 0x41), (chr, 0x61), (up, 0x41)], [(down, 0x42), (chr, 0x62), (up, 0x42)]);
        let between = |k: &[(u32, usize)]| typed(&[&a[..], k, &b[..]].concat());
        for (what, keys, text) in [
            ("Shift", vec![(down, 0x10)], "ab"),
            ("Enter", vec![(down, 0x0D), (chr, 0x0D)], "a\nb"),
            ("Backspace", vec![(down, 0x08), (chr, 0x08)], "ab"),
            ("a dead key and its letter", vec![(down, 0xDD), (dead, 0xB4), (down, 0x45), (chr, 0xE9)], "aéb"),
            ("an arrow", vec![(down, 0x25), (up, 0x25)], "ab"),
            ("a shortcut", vec![(down, 0x11), (down, 0x5A), (chr, 0x1A)], "ab"),
            ("an input method", vec![(down, 0xE5)], "ab"),
        ] {
            assert_eq!(between(&keys), text, "{what}");
        }
    }

    #[test]
    fn all_that_was_typed_is_in_the_draft_whatever_keys_are_between() {
        let (left, delete, letter) = ((0x25, ""), (0x2E, ""), |t| (0x41, t));
        let mut wrong = Vec::new();
        for (keys, document, draft) in [
            (vec![letter("b"), left, letter("a"), letter("e"), left, letter("b")], "baeb", "baeb"),
            (vec![left, letter("a"), delete, letter("b")], "ab", "ab"),
            // Ctrl+Space has a character, which isn't typed text.
            (vec![letter("a"), (CTRL, ""), letter(" "), letter("b")], "a<shortcut>b", "ab"),
        ] {
            for asks in (1..60).flat_map(|a| (a..60).map(move |b| [a, b])) {
                let w = Winit::new(&keys, asks);
                w.run();
                let answers = w.answers.take();
                if *w.document.borrow() != document || answers.iter().any(|has| has.replace("<shortcut>", "") != draft) {
                    wrong.push(format!("{asks:?}: the document has {:?}, the drafts {answers:?}", w.document.borrow()));
                }
            }
        }
        assert!(wrong.is_empty(), "{} wrong: {:#?}", wrong.len(), &wrong[..wrong.len().min(12)]);
        // AltGr is Ctrl and Alt, and types.
        let mut state = [0; 256];
        state[CTRL] = 0x80;
        for (alt, text) in [(0x80, "@"), (0, "")] {
            state[0x12] = alt;
            let w = Winit::new(&[letter("@")], NEVER);
            w.set_state(&state);
            assert_eq!(w.put_back.read(&w, &[]), text, "behind the unfinished key, Alt {alt}");
            let w = Winit::new(&[], NEVER);
            w.set_state(&state);
            assert_eq!(w.put_back.read(&w, &[(WM_KEYDOWN, 0x51), (WM_CHAR, 0x40)]), text, "the unfinished key, Alt {alt}");
        }
    }

    #[test]
    fn a_key_put_back_is_forgotten_once_the_queue_is_empty() {
        let w = Winit::new(&[], NEVER);
        w.put_back.0.borrow_mut().push_back(Key { message: WM_KEYDOWN, wparam: 0x41, lparam: 0, state: [0; 256] });
        w.put_back.hand_over(&w);
        assert!(w.put_back.0.borrow().is_empty(), "the next A would lose its letter");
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
