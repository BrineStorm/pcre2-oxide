//! The PCRE2 port as a library for C programs, pcre2.dll or libpcre2.so,
//! with the functions of pcre2.h for code units of 8, 16 and 32 bits and
//! the POSIX functions. The functions come from the crate pcre2-capi.
//!
//! The memory that the library takes for its work comes from the memory
//! functions of the context or the block of each call, as in the original.

#![cfg_attr(not(test), forbid(unsafe_code))]

pub use pcre2_capi::exports;

// Miri refuses the allocator, see the test below, so it runs without it.
#[cfg(not(miri))]
#[global_allocator]
static ALLOCATOR: pcre2_capi::Allocator = pcre2_capi::Allocator;

#[cfg(test)]
mod tests {
    use std::alloc::{alloc, dealloc, Layout};
    use std::ffi::c_void;
    use std::ptr;
    use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};

    use pcre2_capi::exports::bits8;

    static LIVE: AtomicIsize = AtomicIsize::new(0);
    static CALLS: AtomicUsize = AtomicUsize::new(0);

    unsafe extern "C" fn counting_malloc(size: usize, _: *mut c_void) -> *mut c_void {
        LIVE.fetch_add(1, Ordering::SeqCst);
        CALLS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: an ordinary allocation with its size in front.
        unsafe {
            let block = alloc(Layout::from_size_align(size + 16, 16).unwrap());
            block.cast::<usize>().write(size);
            block.add(16).cast()
        }
    }

    unsafe extern "C" fn counting_free(block: *mut c_void, _: *mut c_void) {
        if block.is_null() {
            return;
        }
        LIVE.fetch_sub(1, Ordering::SeqCst);
        // SAFETY: the block comes from `counting_malloc`.
        unsafe {
            let block = block.cast::<u8>().sub(16);
            let size = block.cast::<usize>().read();
            dealloc(block, Layout::from_size_align(size + 16, 16).unwrap());
        }
    }

    fn calls() -> usize {
        CALLS.load(Ordering::SeqCst)
    }

    // The allocator frees a whole block with its header while a `Box` in
    // it is protected, which the aliasing models of Miri refuse for any
    // allocator with headers written in Rust.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn work_memory_comes_from_the_functions_of_the_caller() {
        let (mut error, mut offset) = (0, 0);
        let pattern = b"(?<n>a+)+b";
        let subject = b"aaaaaaaaaaaaaaaab";
        // SAFETY: every pointer is live where it is used, and each block is
        // freed once.
        unsafe {
            let general = bits8::general_context_create(
                Some(counting_malloc),
                Some(counting_free),
                ptr::null_mut(),
            );
            let context = bits8::compile_context_create(general);
            let before = calls();
            let code = bits8::compile(
                pattern.as_ptr(),
                pattern.len(),
                0,
                &mut error,
                &mut offset,
                context,
            );
            assert!(!code.is_null());
            // The parts of the pattern come from the caller with its block.
            assert!(calls() - before > 1);
            let data = bits8::match_data_create_from_pattern(code, general);
            let before = calls();
            assert_eq!(
                bits8::match_(
                    code,
                    subject.as_ptr(),
                    subject.len(),
                    0,
                    0,
                    data,
                    ptr::null()
                ),
                2
            );
            // The frames of the match come from the functions of the block.
            assert!(calls() > before);
            bits8::match_data_free(data);
            bits8::code_free(code);
            bits8::compile_context_free(context);
            bits8::general_context_free(general);
        }
        assert_eq!(LIVE.load(Ordering::SeqCst), 0);
    }
}
