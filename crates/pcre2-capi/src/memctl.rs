//! Memory for the blocks that the interface hands out. After the memory
//! control of pcre2_context.c and `pcre2_memctl` of pcre2_intmodedep.h.
//!
//! A block of `malloc` starts with a header that has the functions of the
//! general context it came from and its size, so that it can be freed with
//! nothing but its address. The caller sees the address after the header.
//! The objects that do not yet have the layout of the original use it, and
//! so does the allocator of the library.
//!
//! A block of `new_with_memctl` has the functions alone in front of it, as
//! the strings, the lists of strings and the serialized data of the
//! original, which `pcre2_substring_free()` and the like free by their
//! address.

use std::alloc::{GlobalAlloc, Layout, System};
use std::ffi::c_void;
use std::mem::{align_of, size_of};
use std::ptr;

use crate::allocator::with_memctl_checked;

/// A function that gets memory, `void *(*)(size_t, void *)`.
pub type MallocFn = unsafe extern "C" fn(usize, *mut c_void) -> *mut c_void;

/// A function that frees memory, `void (*)(void *, void *)`.
pub type FreeFn = unsafe extern "C" fn(*mut c_void, *mut c_void);

/// The memory functions of a general context with their data,
/// `pcre2_memctl`. Without functions of the caller the blocks with a
/// header come from the system allocator, which the allocator of the
/// library also uses, and the others from the C library.
#[derive(Debug, Clone, Copy)]
#[repr(C)]
pub struct Memctl {
    pub malloc: Option<MallocFn>,
    pub free: Option<FreeFn>,
    pub data: *mut c_void,
}

const _: () = assert!(size_of::<Memctl>() == 24);

impl Memctl {
    pub const DEFAULT: Memctl = Memctl {
        malloc: None,
        free: None,
        data: ptr::null_mut(),
    };
}

/// The header in front of every block.
struct Header {
    memctl: Memctl,
    size: usize,
}

/// The room of the header. It keeps the block after it aligned for any
/// object of the interface.
const HEADER_SIZE: usize = 32;
pub const ALIGN: usize = 16;
const _: () = assert!(size_of::<Header>() <= HEADER_SIZE && align_of::<Header>() <= ALIGN);

/// Gets a block of `size` bytes with the functions of `memctl`. Returns
/// null when there is no memory, or when the memory of the caller is not
/// aligned for the header.
pub fn malloc(memctl: &Memctl, size: usize) -> *mut u8 {
    let Some(total) = size.checked_add(HEADER_SIZE) else {
        return ptr::null_mut();
    };
    let base = match memctl.malloc {
        // SAFETY: the function and its data come from the caller, who
        // promises a function that behaves like malloc().
        Some(malloc) => unsafe { malloc(total, memctl.data) }.cast::<u8>(),
        None => match Layout::from_size_align(total, ALIGN) {
            // SAFETY: the layout has a size above zero.
            Ok(layout) => unsafe { System.alloc(layout) },
            Err(_) => ptr::null_mut(),
        },
    };
    if base.is_null() {
        return base;
    }
    if base.addr() % align_of::<Header>() != 0 {
        // SAFETY: the block came from the function of the caller.
        unsafe { release(memctl, base, total) };
        return ptr::null_mut();
    }
    // The header is found again by the address of the block alone, see
    // `base_of`.
    let _ = base.expose_provenance();
    // SAFETY: the block has room for the header and is aligned for it.
    unsafe {
        base.cast::<Header>().write(Header {
            memctl: *memctl,
            size: total,
        });
        base.add(HEADER_SIZE)
    }
}

/// The start of a block with its header. The address of the block is
/// enough. A pointer that comes back to the library, such as one that Rust
/// made into a reference and passes to the allocator, may have lost the
/// right to the header, which the start of the block has.
fn base_of(block: *const u8) -> *mut u8 {
    ptr::with_exposed_provenance_mut(block.addr() - HEADER_SIZE)
}

/// Gives a whole block back to the function it came from.
///
/// # Safety
///
/// `base` and `total` describe a block that `memctl` gave out.
unsafe fn release(memctl: &Memctl, base: *mut u8, total: usize) {
    match memctl.free {
        // SAFETY: the caller of the function promises the block.
        Some(free) => unsafe { free(base.cast(), memctl.data) },
        None if memctl.malloc.is_none() => {
            // SAFETY: the block came from the system allocator with this
            // layout.
            unsafe { System.dealloc(base, Layout::from_size_align_unchecked(total, ALIGN)) }
        }
        // A general context has both functions of the caller or none.
        None => unreachable!("memory of the caller without a function to free it"),
    }
}

/// Frees a block of `malloc`. Null is ignored.
///
/// # Safety
///
/// `block` is null or came from `malloc` and was not freed.
pub unsafe fn free(block: *mut u8) {
    if block.is_null() {
        return;
    }
    // SAFETY: the header lies in front of the block.
    unsafe {
        let base = base_of(block);
        let Header { memctl, size } = base.cast::<Header>().read();
        release(&memctl, base, size);
    }
}

/// The memory functions that a block came from.
///
/// # Safety
///
/// `block` came from `malloc` and was not freed.
pub unsafe fn memctl_of(block: *const u8) -> Memctl {
    // SAFETY: the header lies in front of the block.
    unsafe { base_of(block).cast::<Header>().read().memctl }
}

/// Makes a value in a new block. The memory of the parts of the value
/// comes from the same functions as the block. Returns null when there is
/// no memory.
pub fn new_object<T>(memctl: &Memctl, make: impl FnOnce() -> T) -> *mut T {
    // Memory of the caller is checked for the alignment of the header.
    const { assert!(align_of::<T>() <= align_of::<Header>()) };
    let block = malloc(memctl, size_of::<T>()).cast::<T>();
    if block.is_null() {
        return block;
    }
    let (value, no_memory) = with_memctl_checked(*memctl, make);
    if no_memory {
        // A part of the value did not fit into the memory of the caller.
        drop(value);
        // SAFETY: the block came from `malloc` and has no value yet.
        unsafe { free(block.cast()) };
        return ptr::null_mut();
    }
    // SAFETY: the block has room for a T and is aligned for it.
    unsafe { block.write(value) };
    block
}

/// Drops a value of `new_object` and frees its block. Null is ignored.
///
/// # Safety
///
/// `object` is null or came from `new_object` with the same type and was
/// not freed.
pub unsafe fn free_object<T>(object: *mut T) {
    if !object.is_null() {
        // SAFETY: the caller promises a live object of `new_object`.
        unsafe {
            ptr::drop_in_place(object);
            free(object.cast());
        }
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::alloc::{alloc, dealloc};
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
        let object = new_object(&memctl, || vec![1u8, 2, 3]);
        assert!(!object.is_null());
        // SAFETY: the object is live.
        unsafe {
            assert_eq!(*object, [1, 2, 3]);
            assert_eq!(memctl_of(object.cast()).data.addr(), 7);
            free_object(object);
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
