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

    /// The memory of a caller that has a count of blocks left.
    struct Budget {
        left: AtomicIsize,
        live: AtomicIsize,
    }

    unsafe extern "C" fn budget_malloc(size: usize, data: *mut c_void) -> *mut c_void {
        // SAFETY: the data is the budget of the test.
        let budget = unsafe { &*data.cast::<Budget>() };
        if budget.left.fetch_sub(1, Ordering::SeqCst) <= 0 {
            return ptr::null_mut();
        }
        budget.live.fetch_add(1, Ordering::SeqCst);
        // SAFETY: an ordinary allocation with its size in front.
        unsafe {
            let block = alloc(Layout::from_size_align(size + 16, 16).unwrap());
            block.cast::<usize>().write(size);
            block.add(16).cast()
        }
    }

    unsafe extern "C" fn budget_free(block: *mut c_void, data: *mut c_void) {
        if block.is_null() {
            return;
        }
        // SAFETY: the data is the budget of the test, and the block comes
        // from `budget_malloc`.
        unsafe {
            (*data.cast::<Budget>()).live.fetch_sub(1, Ordering::SeqCst);
            let block = block.cast::<u8>().sub(16);
            let size = block.cast::<usize>().read();
            dealloc(block, Layout::from_size_align(size + 16, 16).unwrap());
        }
    }

    // Patterns compiled with the tables of the caller point to them. The
    // copy of the tables that the compiler reads is no block of the caller,
    // which gets every block back when it frees its objects, as in the
    // original.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn tables_of_the_caller_leave_no_block_behind() {
        let budget = Budget {
            left: AtomicIsize::new(isize::MAX),
            live: AtomicIsize::new(0),
        };
        let data = (&raw const budget).cast_mut().cast::<c_void>();
        // SAFETY: every pointer is live where it is used, and each block is
        // freed once.
        unsafe {
            let general =
                bits8::general_context_create(Some(budget_malloc), Some(budget_free), data);
            let tables = bits8::maketables(general);
            let context = bits8::compile_context_create(general);
            assert_eq!(bits8::set_character_tables(context, tables), 0);
            let (mut error, mut offset) = (0, 0);
            let codes: Vec<_> = [&b"(a)\\w+"[..], b"[[:alpha:]]+"]
                .iter()
                .map(|pattern| {
                    let code = bits8::compile(
                        pattern.as_ptr(),
                        pattern.len(),
                        0,
                        &mut error,
                        &mut offset,
                        context,
                    );
                    assert!(!code.is_null());
                    code
                })
                .collect();
            for code in codes {
                bits8::code_free(code);
            }
            bits8::compile_context_free(context);
            bits8::maketables_free(general, tables);
            bits8::general_context_free(general);
        }
        assert_eq!(budget.live.load(Ordering::SeqCst), 0);
    }

    // The memory of the caller ends after each count of blocks in turn.
    // Every call then succeeds or reports the lack of memory, and the
    // process lives on.
    #[test]
    #[cfg_attr(miri, ignore)]
    fn a_caller_without_memory_gets_an_error() {
        const NOMEMORY: i32 = -48;
        let budget = Budget {
            left: AtomicIsize::new(0),
            live: AtomicIsize::new(0),
        };
        let data = (&raw const budget).cast_mut().cast::<c_void>();
        let pattern = b"(?<n>a+)+(*MARK:m)[b-x\\d]{2,5}(?=c|d)";
        let subject = b"zaaaaaaaaaaaaaaaab7cd";
        let replacement = b"<$1>";
        let (mut no_code, mut no_match, mut no_text, mut no_copy, mut done) = (0, 0, 0, 0, 0);
        for blocks in 0..300 {
            budget.left.store(blocks, Ordering::SeqCst);
            // SAFETY: every pointer is live where it is used, and each
            // block is freed once. The functions that free ignore null.
            unsafe {
                let general =
                    bits8::general_context_create(Some(budget_malloc), Some(budget_free), data);
                if general.is_null() {
                    continue;
                }
                let context = bits8::compile_context_create(general);
                let (mut error, mut offset) = (0, 0);
                let code = bits8::compile(
                    pattern.as_ptr(),
                    pattern.len(),
                    0,
                    &mut error,
                    &mut offset,
                    context,
                );
                if code.is_null() {
                    // Without a context the pattern is compiled with the
                    // memory of the system.
                    assert!(!context.is_null());
                    assert_eq!(error, 121);
                    no_code += 1;
                }
                let match_data = bits8::match_data_create_from_pattern(code, general);
                if !match_data.is_null() {
                    let rc = bits8::match_(
                        code,
                        subject.as_ptr(),
                        subject.len(),
                        0,
                        0,
                        match_data,
                        ptr::null(),
                    );
                    if rc == NOMEMORY {
                        no_match += 1;
                    } else {
                        assert_eq!(rc, 2);
                    }
                    let mut output = [0u8; 64];
                    let mut length = output.len();
                    let rc = bits8::substitute(
                        code,
                        subject.as_ptr(),
                        subject.len(),
                        0,
                        0,
                        match_data,
                        ptr::null(),
                        replacement.as_ptr(),
                        replacement.len(),
                        output.as_mut_ptr(),
                        &mut length,
                    );
                    if rc == NOMEMORY {
                        assert_eq!(length, usize::MAX);
                        no_text += 1;
                    } else {
                        assert_eq!(rc, 1);
                        assert_eq!(output[..length], *b"z<aaaaaaaaaaaaaaaa>d");
                    }
                    let copy = bits8::code_copy(code);
                    if copy.is_null() {
                        no_copy += 1;
                    } else {
                        done += 1;
                    }
                    bits8::code_free(copy);
                }
                bits8::match_data_free(match_data);
                bits8::code_free(code);
                bits8::compile_context_free(context);
                bits8::general_context_free(general);
            }
            assert_eq!(budget.live.load(Ordering::SeqCst), 0);
        }
        assert!(no_code > 0 && no_match > 0 && no_text > 0 && no_copy > 0 && done > 0);
    }
}
