//! The memory functions of the caller. After the memory control of
//! pcre2_context.c and `pcre2_memctl` of pcre2_intmodedep.h.
//!
//! A block of `new_with_memctl` has the functions in front of it, as the
//! strings, the lists of strings and the serialized data of the original,
//! which `pcre2_substring_free()` and the like free by their address.

use std::ffi::c_void;
use std::mem::size_of;
use std::ptr;

/// A function that gets memory, `void *(*)(size_t, void *)`.
pub type MallocFn = unsafe extern "C" fn(usize, *mut c_void) -> *mut c_void;

/// A function that frees memory, `void (*)(void *, void *)`.
pub type FreeFn = unsafe extern "C" fn(*mut c_void, *mut c_void);

/// The memory functions of a general context with their data,
/// `pcre2_memctl`. Without functions of the caller the blocks come from
/// the C library.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct Memctl {
    pub malloc: Option<MallocFn>,
    pub free: Option<FreeFn>,
    pub data: *mut c_void,
}

const _: () = assert!(size_of::<Memctl>() == 3 * size_of::<usize>());

// SAFETY: the data is only handed back to the functions of the caller.
unsafe impl Send for Memctl {}
// SAFETY: as above.
unsafe impl Sync for Memctl {}

impl Memctl {
    pub const DEFAULT: Memctl = Memctl {
        malloc: None,
        free: None,
        data: ptr::null_mut(),
    };
}

/// The memory functions in front of a string, a list of strings or
/// serialized data, which the original keeps there so that the caller can
/// free the block with its address alone.
pub const MEMCTL_SIZE: usize = size_of::<Memctl>();

/// A block of `size` bytes after the memory functions, in one request of
/// `MEMCTL_SIZE + size` bytes. Gives the address after the functions, or
/// null when there is no memory.
pub fn new_with_memctl(memctl: &Memctl, size: usize) -> *mut u8 {
    let Some(total) = size.checked_add(MEMCTL_SIZE) else {
        return ptr::null_mut();
    };
    let base = memctl.request(total);
    if base.is_null() {
        return base;
    }
    if !base.cast::<Memctl>().is_aligned() {
        // SAFETY: the block came from these functions.
        unsafe { memctl.give_back(base) };
        return ptr::null_mut();
    }
    // SAFETY: the block has room for the functions and is aligned for them.
    unsafe {
        base.cast::<Memctl>().write(*memctl);
        base.add(MEMCTL_SIZE)
    }
}

/// Gives a block of `new_with_memctl` back with the functions in front of
/// it. Null is ignored.
///
/// # Safety
///
/// `block` is null or came from `new_with_memctl` and was not given back.
pub unsafe fn free_with_memctl(block: *mut u8) {
    if block.is_null() {
        return;
    }
    // SAFETY: the functions lie in front of the block, and the pointer of
    // the caller keeps the right to the whole block.
    unsafe {
        let base = block.sub(MEMCTL_SIZE);
        let memctl = base.cast::<Memctl>().read();
        memctl.give_back(base);
    }
}

/// Copies code units into a new block with a zero after them, for the
/// strings that the caller frees with `free_with_memctl`.
pub fn new_string<U: Copy + Default>(memctl: &Memctl, units: &[U]) -> *mut U {
    let Some(size) = (units.len() + 1).checked_mul(size_of::<U>()) else {
        return ptr::null_mut();
    };
    let block = new_with_memctl(memctl, size).cast::<U>();
    if !block.is_null() {
        // SAFETY: the block has room for the units and the zero.
        unsafe {
            ptr::copy_nonoverlapping(units.as_ptr(), block, units.len());
            block.add(units.len()).write(U::default());
        }
    }
    block
}

/// A new block of `count` code units that are zero, for the strings that
/// the caller frees with `free_with_memctl`.
pub fn new_zeroed<U>(memctl: &Memctl, count: usize) -> *mut U {
    let Some(size) = count.checked_mul(size_of::<U>()) else {
        return ptr::null_mut();
    };
    let block = new_with_memctl(memctl, size);
    if !block.is_null() {
        // SAFETY: the block has room for `size` bytes.
        unsafe { block.write_bytes(0, size) };
    }
    block.cast::<U>()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{alloc, dealloc, Layout};
    use std::sync::atomic::{AtomicUsize, Ordering};

    static CALLS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn counting_malloc(size: usize, data: *mut c_void) -> *mut c_void {
        CALLS.fetch_add(1, Ordering::SeqCst);
        assert_eq!(data.addr(), 7);
        // SAFETY: an ordinary allocation with its size in front, which
        // `counting_free` gives back.
        unsafe {
            let block = alloc(Layout::from_size_align(size + 16, 16).unwrap());
            block.cast::<usize>().write(size);
            block.add(16).cast()
        }
    }

    unsafe extern "C" fn counting_free(block: *mut c_void, _data: *mut c_void) {
        CALLS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: the block comes from `counting_malloc`.
        unsafe {
            let block = block.cast::<u8>().sub(16);
            let size = block.cast::<usize>().read();
            dealloc(block, Layout::from_size_align(size + 16, 16).unwrap());
        }
    }

    #[test]
    fn blocks_go_back_to_their_functions() {
        let memctl = Memctl {
            malloc: Some(counting_malloc),
            free: Some(counting_free),
            data: ptr::without_provenance_mut(7),
        };
        let block = new_with_memctl(&memctl, 3);
        assert!(!block.is_null());
        // SAFETY: the block is live.
        unsafe {
            assert_eq!(
                block.sub(MEMCTL_SIZE).cast::<Memctl>().read().data.addr(),
                7
            );
            free_with_memctl(block);
        }
        assert_eq!(CALLS.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn strings_end_with_a_zero() {
        let string = new_string(&Memctl::DEFAULT, &[0x41u16, 0x42]);
        // SAFETY: the string has three units.
        unsafe {
            assert_eq!(std::slice::from_raw_parts(string, 3), [0x41, 0x42, 0]);
            free_with_memctl(string.cast());
        }
    }
}
