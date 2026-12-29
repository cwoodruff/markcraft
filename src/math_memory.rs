//! The memory MathJax's JavaScript engine (QuickJS, see math.rs) runs in.
//!
//! QuickJS isn't safe once memory has run out. A failed allocation can leave
//! its objects half made, and freeing the engine then stops the whole program
//! at a failed assertion, taking unsaved text with it. So with this allocator:
//!
//! - QuickJS never sees a failed allocation. Past `limit` it still gets what
//!   it asks for, and `full` tells math.rs to interrupt the equation, which
//!   QuickJS handles well. If that takes so long that it reaches `most`, or
//!   the computer has no memory left, `Memory::run_out` gives up the thread.
//! - QuickJS is never asked to free itself. Every block it has is on a list,
//!   and `free_all` hands them all back at once without running any of its code.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::{Cell, RefCell};
use std::ptr::null_mut;
use std::rc::Rc;

/// In front of every block. Its size is a multiple of 16, so the blocks are
/// aligned like malloc's.
#[repr(C, align(16))]
struct Header {
    before: *mut Header,
    after: *mut Header,
    /// The whole block, with this header.
    size: usize,
}

const HEADER: usize = size_of::<Header>();

/// One engine's memory, in bytes.
pub struct Memory {
    first: Cell<*mut Header>,
    used: Cell<usize>,
    limit: usize,
    most: usize,
    full: Cell<bool>,
    on_out: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl Memory {
    /// `on_out` is called at most once, after `run_out` has freed the memory.
    pub fn new(limit: usize, most: usize, on_out: Box<dyn FnOnce()>) -> Rc<Memory> {
        Rc::new(Memory { first: Cell::new(null_mut()), used: Cell::new(0), limit, most, full: Cell::new(false), on_out: RefCell::new(Some(on_out)) })
    }

    /// Whether it has ever gone over `limit`.
    pub fn full(&self) -> bool {
        self.full.get()
    }

    /// Frees every block. QuickJS's own bookkeeping in Rust (about a kilobyte) stays behind.
    ///
    /// # Safety
    /// None of the engine's code may run afterwards, nor anything that touches its values.
    pub unsafe fn free_all(&self) {
        let mut at = self.first.replace(null_mut());
        while !at.is_null() {
            // SAFETY: the list has exactly the blocks `insert` put there and `remove` hasn't taken out.
            unsafe {
                let (after, size) = ((*at).after, (*at).size);
                System.dealloc(at.cast(), Layout::from_size_align_unchecked(size, align_of::<Header>()));
                at = after;
            }
        }
        self.used.set(0);
    }

    /// Never calls `on_out`.
    pub fn done(&self) {
        self.on_out.take();
    }

    /// The layout of a block with room for `size` bytes, counted as used
    /// instead of `old` bytes. There's no way back if there isn't room.
    fn reserve(&self, old: usize, size: Option<usize>) -> Layout {
        let layout = size
            .and_then(|s| s.checked_add(HEADER)?.checked_next_multiple_of(align_of::<Header>()))
            .and_then(|s| Layout::from_size_align(s, align_of::<Header>()).ok());
        let Some(layout) = layout else { self.run_out() };
        let used = (self.used.get() - old).saturating_add(layout.size());
        if used > self.most {
            self.run_out();
        }
        if used > self.limit {
            self.full.set(true);
        }
        self.used.set(used);
        layout
    }

    /// Puts a new block on the list; returns the part QuickJS uses.
    fn insert(&self, block: *mut u8, size: usize) -> *mut u8 {
        if block.is_null() {
            self.run_out();
        }
        let block: *mut Header = block.cast();
        let after = self.first.replace(block);
        // SAFETY: `block` was just allocated with room for a header, and `after` is on the list.
        unsafe {
            block.write(Header { before: null_mut(), after, size });
            if !after.is_null() {
                (*after).before = block;
            }
            block.cast::<u8>().add(HEADER)
        }
    }

    /// Takes a block off the list.
    ///
    /// # Safety
    /// `block` must be on it.
    unsafe fn remove(&self, block: *mut Header) {
        // SAFETY: its neighbours are on the list too.
        unsafe {
            let Header { before, after, .. } = block.read();
            if before.is_null() {
                self.first.set(after);
            } else {
                (*before).after = after;
            }
            if !after.is_null() {
                (*after).before = before;
            }
        }
    }

    /// QuickJS is waiting for memory that isn't there. It must never run again,
    /// so its thread stops here for good: what it has is freed, someone else is
    /// told, and only the thread's own stack is left behind.
    fn run_out(&self) -> ! {
        // SAFETY: this thread is the only one that runs the engine, and it never returns.
        unsafe { self.free_all() };
        if let Some(tell) = self.on_out.take() {
            tell();
        }
        loop {
            std::thread::park();
        }
    }
}

/// The same memory, as QuickJS wants it.
pub struct Allocator(pub Rc<Memory>);

// SAFETY: every pointer handed out has `size - HEADER` usable bytes behind a
// header, aligned to 16, and stays valid until it's freed here.
unsafe impl rquickjs::allocator::Allocator for Allocator {
    fn alloc(&mut self, size: usize) -> *mut u8 {
        let layout = self.0.reserve(0, Some(size));
        // SAFETY: the layout has room for a header, so it isn't empty.
        self.0.insert(unsafe { System.alloc(layout) }, layout.size())
    }

    fn calloc(&mut self, count: usize, size: usize) -> *mut u8 {
        let layout = self.0.reserve(0, count.checked_mul(size));
        // SAFETY: as in `alloc`.
        self.0.insert(unsafe { System.alloc_zeroed(layout) }, layout.size())
    }

    unsafe fn dealloc(&mut self, ptr: *mut u8) {
        // SAFETY: the caller got `ptr` from this allocator.
        unsafe {
            let block: *mut Header = ptr.sub(HEADER).cast();
            let size = (*block).size;
            self.0.remove(block);
            self.0.used.set(self.0.used.get() - size);
            System.dealloc(block.cast(), Layout::from_size_align_unchecked(size, align_of::<Header>()));
        }
    }

    unsafe fn realloc(&mut self, ptr: *mut u8, new_size: usize) -> *mut u8 {
        // SAFETY: the caller got `ptr` from this allocator. The block is still
        // whole and on the list if `reserve` has to give up.
        unsafe {
            let block: *mut Header = ptr.sub(HEADER).cast();
            let old = (*block).size;
            let layout = self.0.reserve(old, Some(new_size));
            self.0.remove(block);
            let new = System.realloc(block.cast(), Layout::from_size_align_unchecked(old, align_of::<Header>()), layout.size());
            if new.is_null() {
                // The old block is still there: back on the list, to be freed with the rest.
                self.0.insert(block.cast(), old);
            }
            self.0.insert(new, layout.size())
        }
    }

    unsafe fn usable_size(ptr: *mut u8) -> usize {
        // SAFETY: the caller got `ptr` from this allocator.
        unsafe { (*ptr.sub(HEADER).cast::<Header>()).size - HEADER }
    }
}
