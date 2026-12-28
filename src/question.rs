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
#![cfg_attr(not(windows), allow(dead_code))]

use std::time::Duration;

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

pub trait ShowBox {
    /// Shows the box and waits for the answer.
    fn show_box(self) -> rfd::MessageDialogResult;
}

impl ShowBox for rfd::MessageDialog {
    fn show_box(self) -> rfd::MessageDialogResult {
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
    use super::Keys;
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
    const WM_KEYFIRST: u32 = 0x0100;
    const WM_KEYUP: u32 = 0x0101;
    const WM_SYSKEYUP: u32 = 0x0105;
    const WM_KEYLAST: u32 = 0x0109;
    const GWLP_WNDPROC: i32 = -4;
    const GA_ROOT: u32 = 2;
    const WH_GETMESSAGE: i32 = 3;

    #[link(name = "user32")]
    unsafe extern "system" {
        fn CallNextHookEx(hook: *mut c_void, code: i32, wparam: usize, lparam: isize) -> isize;
        fn CallWindowProcW(proc: isize, hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
        fn DefWindowProcW(hwnd: Hwnd, message: u32, wparam: usize, lparam: isize) -> isize;
        fn GetAncestor(hwnd: Hwnd, what: u32) -> Hwnd;
        fn GetClassNameW(hwnd: Hwnd, name: *mut u16, len: i32) -> i32;
        fn IsIconic(hwnd: Hwnd) -> i32;
        fn IsWindowVisible(hwnd: Hwnd) -> i32;
        fn SetWindowLongPtrW(hwnd: Hwnd, what: i32, value: isize) -> isize;
        fn SetWindowsHookExW(what: i32, hook: unsafe extern "system" fn(i32, usize, isize) -> isize, module: *mut c_void, thread: u32) -> *mut c_void;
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
        // Not set only while `watch` is still putting this in place.
        // SAFETY: as above, and `before` is what Windows gave us to call.
        match WINITS.get() {
            Some(&before) => unsafe { CallWindowProcW(before, hwnd, message, wparam, lparam) },
            None => unsafe { DefWindowProcW(hwnd, message, wparam, lparam) },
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
