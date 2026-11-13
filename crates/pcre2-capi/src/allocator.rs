//! The allocator of the library for C programs. The original takes the
//! memory for its work, such as the frames of a match, from the memory
//! functions of the context or the block that the work belongs to. The
//! port takes that memory from the allocator of Rust, so the library for C
//! programs installs this allocator, which hands each request to the
//! memory functions of the call that runs on the thread. Outside such a
//! call the memory comes from the system allocator.
//!
//! Each block has the header of `memctl`, which names the functions that
//! free it, so a block may be freed during any other call.

// The value of the thread is made in a const block, which the lint misses.
#![allow(clippy::missing_const_for_thread_local)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::memctl::{self, Memctl, ALIGN};

// The memory functions of the call that runs on this thread.
thread_local! {
    static CURRENT: Cell<Memctl> = const { Cell::new(Memctl::DEFAULT) };
}

/// Whether a general context got memory functions of a caller. Until then
/// every call works with the system allocator and needs no look at the
/// thread, which costs calls of the system on Windows.
static CALLER_FUNCTIONS: AtomicBool = AtomicBool::new(false);

/// Notes that a general context has memory functions of the caller.
pub fn note_caller_functions() {
    CALLER_FUNCTIONS.store(true, Ordering::Release);
}

/// Runs a call with the memory functions of its context or block, and
/// restores the functions of an outer call afterwards, as for a callout
/// that calls the library again.
pub fn with_memctl<R>(memctl: Memctl, call: impl FnOnce() -> R) -> R {
    if !CALLER_FUNCTIONS.load(Ordering::Acquire) {
        return call();
    }
    struct Restore(Memctl);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = CURRENT.try_with(|current| current.set(self.0));
        }
    }
    let Ok(outer) = CURRENT.try_with(Cell::get) else {
        return call();
    };
    // The default functions inside the default functions change nothing,
    // and each look at the thread is a call of the system on Windows.
    if memctl.malloc.is_none() && outer.malloc.is_none() {
        return call();
    }
    let _ = CURRENT.try_with(|current| current.set(memctl));
    let _restore = Restore(outer);
    call()
}

/// The global allocator of the library for C programs.
pub struct Allocator;

// SAFETY: blocks come from `memctl::malloc`, which aligns them to `ALIGN`,
// or from the system allocator for a larger alignment, and each goes back
// the same way, which the alignment of its layout tells.
unsafe impl GlobalAlloc for Allocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if layout.align() > ALIGN {
            // SAFETY: the caller promises a layout with a size.
            return unsafe { System.alloc(layout) };
        }
        if !CALLER_FUNCTIONS.load(Ordering::Acquire) {
            return memctl::malloc(&Memctl::DEFAULT, layout.size());
        }
        let memctl = CURRENT.try_with(Cell::get).unwrap_or(Memctl::DEFAULT);
        // Memory that a function of the caller takes from Rust comes from
        // the system allocator. Without a function of the caller the thread
        // needs no other look, which costs a call of the system on Windows.
        if memctl.malloc.is_none() {
            return memctl::malloc(&memctl, layout.size());
        }
        with_memctl(Memctl::DEFAULT, || memctl::malloc(&memctl, layout.size()))
    }

    unsafe fn dealloc(&self, block: *mut u8, layout: Layout) {
        if layout.align() > ALIGN {
            // SAFETY: the block came from the system allocator.
            unsafe { System.dealloc(block, layout) };
        } else {
            // SAFETY: the block came from `memctl::malloc`. A block of the
            // system allocator goes back without a look at the thread.
            unsafe {
                if memctl::memctl_of(block).free.is_none() {
                    memctl::free(block);
                } else {
                    with_memctl(Memctl::DEFAULT, || memctl::free(block));
                }
            }
        }
    }
}
