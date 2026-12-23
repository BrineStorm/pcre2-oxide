//! Calls of the exported functions as a C program makes them.

use std::cell::Cell;
use std::ffi::c_int;
use std::ptr;

use pcre2_oxide::raw::*;

use crate::exports::{bits16, bits32, bits8};

mod arguments;

#[test]
fn compile_reports_errors_like_the_original() {
    let (mut error, mut offset) = (0, 0);
    // SAFETY: the pattern has its zero and the pointers are valid.
    unsafe {
        let code = bits8::compile(
            c"a(b".as_ptr().cast(),
            PCRE2_ZERO_TERMINATED,
            0,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        assert!(code.is_null());
        assert_eq!((error, offset), (114, 3));
        let code = bits8::compile(ptr::null(), 1, 0, &mut error, &mut offset, ptr::null());
        assert!(code.is_null());
        assert_eq!(error, 116);
        let code = bits8::compile(
            b"a".as_ptr(),
            1,
            0,
            ptr::null_mut(),
            &mut offset,
            ptr::null(),
        );
        assert!(code.is_null());
    }
}

#[test]
fn pattern_info_gives_sizes_and_values() {
    let (mut error, mut offset) = (0, 0);
    // SAFETY: the pattern and the fields are valid.
    unsafe {
        let pattern = [u16::from(b'('), u16::from(b'a'), u16::from(b')'), 0x100];
        let code = bits16::compile(pattern.as_ptr(), 4, 0, &mut error, &mut offset, ptr::null());
        assert!(!code.is_null());
        assert_eq!(
            bits16::pattern_info(code, PCRE2_INFO_SIZE, ptr::null_mut()),
            size_of::<usize>() as i32
        );
        assert_eq!(
            bits16::pattern_info(code, PCRE2_INFO_CAPTURECOUNT, ptr::null_mut()),
            4
        );
        let mut count = 0u32;
        assert_eq!(
            bits16::pattern_info(code, PCRE2_INFO_CAPTURECOUNT, (&raw mut count).cast()),
            0
        );
        assert_eq!(count, 1);
        let mut limit = 0u32;
        assert_eq!(
            bits16::pattern_info(code, PCRE2_INFO_MATCHLIMIT, (&raw mut limit).cast()),
            PCRE2_ERROR_UNSET
        );
        assert_eq!(limit, u32::MAX);
        // A 16-bit pattern is refused by the 8-bit functions.
        let other = code.cast();
        assert_eq!(
            bits8::pattern_info(other, PCRE2_INFO_CAPTURECOUNT, (&raw mut count).cast()),
            PCRE2_ERROR_BADMODE
        );
        let copy = bits16::code_copy(code);
        bits16::code_free(code);
        assert_eq!(
            bits16::pattern_info(copy, PCRE2_INFO_CAPTURECOUNT, (&raw mut count).cast()),
            0
        );
        bits16::code_free(copy);
    }
}

#[test]
fn config_gives_strings_in_code_units() {
    let mut version = [0u16; 32];
    // SAFETY: the buffer has room for the version.
    let length = unsafe { bits16::config(PCRE2_CONFIG_VERSION, version.as_mut_ptr().cast()) };
    let text: String = version[..length as usize - 1]
        .iter()
        .map(|&u| char::from(u as u8))
        .collect();
    assert!(text.starts_with("10.50 "));
    // SAFETY: no field is written.
    assert_eq!(
        unsafe { bits8::config(PCRE2_CONFIG_JITTARGET, ptr::null_mut()) },
        PCRE2_ERROR_BADOPTION
    );
}

#[test]
fn recursion_guard_stops_compilation() {
    unsafe extern "C" fn guard(depth: u32, data: *mut std::ffi::c_void) -> c_int {
        // SAFETY: the data is the depth limit of the test.
        c_int::from(depth > unsafe { *data.cast::<u32>() })
    }
    let mut limit = 2u32;
    let (mut error, mut offset) = (0, 0);
    // SAFETY: the context, the data and the pattern live through the test.
    unsafe {
        let context = bits8::compile_context_create(ptr::null());
        bits8::set_compile_recursion_guard(context, Some(guard), (&raw mut limit).cast());
        let code = bits8::compile(
            b"((((a))))".as_ptr(),
            9,
            0,
            &mut error,
            &mut offset,
            context,
        );
        assert!(code.is_null());
        assert_eq!(error, 133);
        bits8::compile_context_free(context);
    }
}

#[test]
fn match_gives_offsets_mark_and_strings() {
    let (mut error, mut offset) = (0, 0);
    let pattern = b"(?<x>b)(*MARK:m)c";
    // SAFETY: the pattern, the subject and the blocks live through the test.
    unsafe {
        let code = bits8::compile(
            pattern.as_ptr(),
            pattern.len(),
            0,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        let data = bits8::match_data_create_from_pattern(code, ptr::null());
        let subject = b"abcbc";
        assert_eq!(
            bits8::match_(code, subject.as_ptr(), 5, 0, 0, data, ptr::null()),
            2
        );
        assert_eq!(
            std::slice::from_raw_parts(bits8::get_ovector_pointer(data), 4),
            [1, 3, 1, 2]
        );
        assert_eq!(*bits8::get_mark(data), b'm');
        assert_eq!(*bits8::get_mark(data).add(1), 0);

        let (mut list, mut lengths) = (ptr::null_mut(), ptr::null_mut());
        assert_eq!(bits8::substring_list_get(data, &mut list, &mut lengths), 0);
        assert_eq!(std::slice::from_raw_parts(*list, 3), b"bc\0");
        assert_eq!(std::slice::from_raw_parts(*list.add(1), 2), b"b\0");
        assert!((*list.add(2)).is_null());
        assert_eq!(std::slice::from_raw_parts(lengths, 2), [2, 1]);
        bits8::substring_list_free(list);

        let (mut start, mut options) = (0, 0);
        assert_eq!(bits8::next_match(data, &mut start, &mut options), 1);
        assert_eq!((start, options), (3, 0));
        let mut buffer = [0u8; 4];
        let mut size = buffer.len();
        assert_eq!(
            bits8::substring_copy_byname(
                data,
                c"x".as_ptr().cast(),
                buffer.as_mut_ptr(),
                &mut size
            ),
            0
        );
        assert_eq!((size, buffer[0]), (1, b'b'));
        bits8::match_data_free(data);
        bits8::code_free(code);
    }
}

#[test]
fn substitution_and_serialization_round_trip() {
    let (mut error, mut offset) = (0, 0);
    // SAFETY: the strings, the buffers and the blocks live through the test.
    unsafe {
        let code = bits32::compile(
            [0x61u32, 0x2b].as_ptr(),
            2,
            0,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        let subject = [0x78u32, 0x61, 0x61, 0x79];
        let replacement = [0x2du32];
        let mut buffer = [0u32; 8];
        let mut length = buffer.len();
        let rc = bits32::substitute(
            code,
            subject.as_ptr(),
            4,
            0,
            0,
            ptr::null_mut(),
            ptr::null(),
            replacement.as_ptr(),
            1,
            buffer.as_mut_ptr(),
            &mut length,
        );
        assert_eq!((rc, length), (1, 3));
        assert_eq!(buffer[..4], [0x78, 0x2d, 0x79, 0]);

        let codes = [code.cast_const()];
        let (mut bytes, mut size) = (ptr::null_mut(), 0);
        assert_eq!(
            bits32::serialize_encode(codes.as_ptr(), 1, &mut bytes, &mut size, ptr::null()),
            1
        );
        assert_eq!(bits32::serialize_get_number_of_codes(bytes), 1);
        assert_eq!(
            bits8::serialize_get_number_of_codes(bytes),
            PCRE2_ERROR_BADMODE
        );
        let mut decoded = [ptr::null_mut(); 1];
        assert_eq!(
            bits32::serialize_decode(decoded.as_mut_ptr(), 1, bytes, ptr::null()),
            1
        );
        // Data whose code does not end with its last code unit is refused,
        // and no pattern is made.
        bytes.add(size - 4).write(1);
        let mut refused = [ptr::null_mut(); 1];
        assert_eq!(
            bits32::serialize_decode(refused.as_mut_ptr(), 1, bytes, ptr::null()),
            PCRE2_ERROR_BADSERIALIZEDDATA
        );
        assert!(refused[0].is_null());
        bits32::serialize_free(bytes);
        let mut size_of_copy = 0usize;
        bits32::pattern_info(decoded[0], PCRE2_INFO_SIZE, (&raw mut size_of_copy).cast());
        let mut size_of_code = 0usize;
        bits32::pattern_info(code, PCRE2_INFO_SIZE, (&raw mut size_of_code).cast());
        assert_eq!(size_of_copy, size_of_code);
        bits32::code_free(decoded[0]);
        bits32::code_free(code);
    }
}

#[test]
fn mark_points_into_the_pattern() {
    let (mut error, mut offset) = (0, 0);
    let pattern = b"(*MARK:first)a";
    // SAFETY: the pattern, the subject and the blocks live through the test.
    unsafe {
        let code = bits8::compile(
            pattern.as_ptr(),
            pattern.len(),
            0,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        let data = bits8::match_data_create(4, ptr::null());
        assert_eq!(
            bits8::match_(code, b"a".as_ptr(), 1, 0, 0, data, ptr::null()),
            1
        );
        let mark = bits8::get_mark(data);
        // The length of the name is in the code unit before it.
        assert_eq!(*mark.sub(1), 5);
        bits8::match_data_free(data);
        // The mark lives as long as the pattern.
        assert_eq!(std::slice::from_raw_parts(mark, 6), b"first\0");
        bits8::code_free(code);
    }
}

#[test]
fn callouts_may_read_the_match_data_and_the_pattern() {
    use std::ffi::c_void;
    unsafe extern "C" fn callout(
        block: *mut crate::matcher::CalloutBlockC<u8>,
        data: *mut c_void,
    ) -> c_int {
        // SAFETY: the block comes from the match, the data is its match
        // data, which shows the results of the match before.
        unsafe {
            let block = &*block;
            let mark = block.mark;
            assert_eq!((*mark.sub(1), *mark, *mark.add(2)), (2, b'a', 0));
            let string = block.callout_string;
            assert_eq!(*string.sub(1), b'"');
            assert_eq!(*string.add(block.callout_string_length), 0);
            let data = data.cast();
            assert_eq!(bits8::get_ovector_count(data), 2);
            assert_eq!(*bits8::get_ovector_pointer(data), 7);
        }
        0
    }
    unsafe extern "C" fn substitute_callout(
        _: *mut crate::substitute::SubstituteCalloutBlockC<u8>,
        data: *mut c_void,
    ) -> c_int {
        // SAFETY: the data is the match data of the substitution.
        unsafe { *bits8::get_ovector_pointer(data.cast()) as c_int }
    }
    let (mut error, mut offset) = (0, 0);
    let pattern = b"(*MARK:ab)x(?C\"str\")y";
    // SAFETY: the pattern, the subject and the blocks live through the test.
    unsafe {
        let code = bits8::compile(
            pattern.as_ptr(),
            pattern.len(),
            0,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        let data = bits8::match_data_create(2, ptr::null());
        let subject = b"0123456xyxy";
        assert_eq!(
            bits8::match_(code, subject.as_ptr(), 11, 0, 0, data, ptr::null()),
            1
        );
        let context = bits8::match_context_create(ptr::null());
        bits8::set_callout(context, Some(callout), data.cast());
        assert_eq!(
            bits8::match_(code, subject.as_ptr(), 11, 8, 0, data, context),
            1
        );
        assert_eq!(*bits8::get_ovector_pointer(data), 9);
        // The substitute callout sees the results of the match before the
        // substitution, which starts at 9.
        bits8::set_callout(context, None, ptr::null_mut());
        bits8::set_substitute_callout(context, Some(substitute_callout), data.cast());
        let mut buffer = [0u8; 16];
        let mut length = buffer.len();
        let rc = bits8::substitute(
            code,
            subject.as_ptr(),
            11,
            9,
            0,
            data,
            context,
            b"-".as_ptr(),
            1,
            buffer.as_mut_ptr(),
            &mut length,
        );
        // A positive result of the callout keeps the matched text, and the
        // substitution counts as in the original.
        assert_eq!((rc, length), (1, 11));
        assert_eq!(buffer[9..11], *b"xy");
        bits8::match_context_free(context);
        bits8::match_data_free(data);
        bits8::code_free(code);
    }
}

#[test]
fn callout_may_change_its_own_context() {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicU32, Ordering};
    static CALLS: AtomicU32 = AtomicU32::new(0);
    unsafe extern "C" fn callout(
        _: *mut crate::matcher::CalloutBlockC<u8>,
        data: *mut c_void,
    ) -> c_int {
        CALLS.fetch_add(1, Ordering::SeqCst);
        // SAFETY: the data is the match context of the test.
        unsafe { bits8::set_callout(data.cast(), None, ptr::null_mut()) };
        0
    }
    let (mut error, mut offset) = (0, 0);
    let pattern = b"(?C1)a(?C2)b(?C3)";
    // SAFETY: the pattern, the subject and the blocks live through the test.
    unsafe {
        let code = bits8::compile(
            pattern.as_ptr(),
            pattern.len(),
            0,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        let context = bits8::match_context_create(ptr::null());
        bits8::set_callout(context, Some(callout), context.cast());
        let data = bits8::match_data_create(4, ptr::null());
        assert_eq!(
            bits8::match_(code, b"ab".as_ptr(), 2, 0, 0, data, context),
            1
        );
        // The match goes on with the callout it started with.
        assert_eq!(CALLS.load(Ordering::SeqCst), 3);
        bits8::match_data_free(data);
        bits8::match_context_free(context);
        bits8::code_free(code);
    }
}

/// The memory functions of the sweep, which count the live blocks.
#[test]
fn a_callout_may_match_again_with_the_same_block() {
    use std::alloc::{alloc, dealloc, Layout};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicIsize, Ordering};
    struct Again {
        code: *const crate::compile::CodeBlock<u8>,
        data: *mut crate::match_data::MatchDataBlock<u8>,
        calls: u32,
    }
    unsafe extern "C" fn malloc(size: usize, live: *mut c_void) -> *mut c_void {
        // SAFETY: the data is the count of the test, and the allocation
        // has its size in front.
        unsafe {
            (*live.cast::<AtomicIsize>()).fetch_add(1, Ordering::SeqCst);
            let block = alloc(Layout::from_size_align(size + 16, 16).unwrap());
            block.cast::<usize>().write(size);
            block.add(16).cast()
        }
    }
    unsafe extern "C" fn free(block: *mut c_void, live: *mut c_void) {
        if block.is_null() {
            return;
        }
        // SAFETY: the block comes from `malloc`.
        unsafe {
            (*live.cast::<AtomicIsize>()).fetch_sub(1, Ordering::SeqCst);
            let block = block.cast::<u8>().sub(16);
            let size = block.cast::<usize>().read();
            dealloc(block, Layout::from_size_align(size + 16, 16).unwrap());
        }
    }
    unsafe extern "C" fn callout(
        _: *mut crate::matcher::CalloutBlockC<u8>,
        again: *mut c_void,
    ) -> c_int {
        // SAFETY: the data is the state of the test, whose pattern and
        // block are live.
        unsafe {
            let again = &mut *again.cast::<Again>();
            again.calls += 1;
            let rc = bits8::match_(again.code, b"ab".as_ptr(), 2, 0, 0, again.data, ptr::null());
            assert_eq!(rc, 1);
        }
        0
    }
    let live = AtomicIsize::new(0);
    let (mut error, mut offset) = (0, 0);
    let pattern = b"a(?C1)b";
    // SAFETY: the pattern, the subject and the blocks live through the test.
    unsafe {
        let general = bits8::general_context_create(
            Some(malloc),
            Some(free),
            (&raw const live).cast_mut().cast(),
        );
        let code = bits8::compile(
            pattern.as_ptr(),
            pattern.len(),
            0,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        let data = bits8::match_data_create(4, general);
        let mut again = Again {
            code,
            data,
            calls: 0,
        };
        let context = bits8::match_context_create(ptr::null());
        bits8::set_callout(context, Some(callout), (&raw mut again).cast());
        assert_eq!(
            bits8::match_(code, b"ab".as_ptr(), 2, 0, 0, data, context),
            1
        );
        assert_eq!(again.calls, 1);
        bits8::match_data_free(data);
        bits8::match_context_free(context);
        bits8::code_free(code);
        bits8::general_context_free(general);
        // The buffer of frames of the match in the callout went back.
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }
}

/// The matches in the callouts need buffers of different sizes, and the
/// match around them needs a larger one between the callouts.
#[test]
fn callouts_may_match_again_after_the_frames_have_grown() {
    use std::ffi::c_void;
    struct Again {
        code: *const crate::compile::CodeBlock<u8>,
        data: *mut crate::match_data::MatchDataBlock<u8>,
        text: Vec<u8>,
        calls: u32,
    }
    unsafe extern "C" fn callout(
        _: *mut crate::matcher::CalloutBlockC<u8>,
        again: *mut c_void,
    ) -> c_int {
        // SAFETY: the data is the state of the test, whose pattern and
        // block are live.
        unsafe {
            let again = &mut *again.cast::<Again>();
            again.calls += 1;
            let length = if again.calls == 1 { 1 } else { 3_000 };
            let text = again.text.as_ptr();
            let rc = bits8::match_(again.code, text, length, 0, 0, again.data, ptr::null());
            assert_eq!(rc, 2);
        }
        0
    }
    let compile = |pattern: &[u8]| {
        let (mut error, mut offset) = (0, 0);
        // SAFETY: the pattern lives through the call.
        let code = unsafe {
            bits8::compile(
                pattern.as_ptr(),
                pattern.len(),
                0,
                &mut error,
                &mut offset,
                ptr::null(),
            )
        };
        assert!(!code.is_null(), "{error} at {offset}");
        code
    };
    let code = compile(b"(?C1)(?:(a)|b)*(?C2)");
    let inner = compile(b"(?:(a)|b)*");
    // SAFETY: the patterns, the subject and the blocks live through the test.
    unsafe {
        let data = bits8::match_data_create(4, ptr::null());
        let text = vec![b'a'; 9_000];
        let mut again = Again {
            code: inner,
            data,
            text: text.clone(),
            calls: 0,
        };
        let context = bits8::match_context_create(ptr::null());
        bits8::set_callout(context, Some(callout), (&raw mut again).cast());
        let rc = bits8::match_(code, text.as_ptr(), text.len(), 0, 0, data, context);
        assert_eq!((rc, again.calls), (2, 2));
        bits8::match_data_free(data);
        bits8::match_context_free(context);
        bits8::code_free(inner);
        bits8::code_free(code);
    }
}

mod counted {
    use std::alloc::{alloc, dealloc, Layout};
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicIsize, Ordering};

    pub static LIVE: AtomicIsize = AtomicIsize::new(0);

    pub unsafe extern "C" fn malloc(size: usize, _: *mut c_void) -> *mut c_void {
        LIVE.fetch_add(1, Ordering::SeqCst);
        // SAFETY: an ordinary allocation with its size in front.
        unsafe {
            let block = alloc(Layout::from_size_align(size + 16, 16).unwrap());
            block.cast::<usize>().write(size);
            block.add(16).cast()
        }
    }

    pub unsafe extern "C" fn free(block: *mut c_void, _: *mut c_void) {
        if block.is_null() {
            return;
        }
        LIVE.fetch_sub(1, Ordering::SeqCst);
        // SAFETY: the block comes from `malloc`.
        unsafe {
            let block = block.cast::<u8>().sub(16);
            let size = block.cast::<usize>().read();
            dealloc(block, Layout::from_size_align(size + 16, 16).unwrap());
        }
    }
}

/// A string of 16-bit units with its zero.
fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// Calls the functions that the other tests leave out, with the memory
/// functions of a caller, so that Miri sees each of them once.
#[test]
fn every_function_works_with_memory_of_the_caller() {
    use std::ffi::c_void;
    unsafe extern "C" fn enumerate(
        block: *mut crate::compile::CalloutEnumerateBlock<u16>,
        data: *mut c_void,
    ) -> c_int {
        // SAFETY: the block comes from the enumeration, the data is the
        // count of the test.
        unsafe {
            *data.cast::<u32>() += 1;
            let block = &*block;
            if !block.callout_string.is_null() {
                assert_eq!(*block.callout_string.sub(1), u16::from(b'"'));
                assert_eq!(*block.callout_string.add(block.callout_string_length), 0);
            }
        }
        0
    }
    unsafe extern "C" fn upper(
        input: *const u16,
        length: usize,
        output: *mut u16,
        room: usize,
        _: c_int,
        _: *mut c_void,
    ) -> usize {
        for i in 0..length.min(room) {
            // SAFETY: the substitution promises the input and the room.
            unsafe {
                let unit = *input.add(i);
                *output.add(i) = if (0x61..=0x7a).contains(&unit) {
                    unit - 0x20
                } else {
                    unit
                };
            }
        }
        length
    }
    let (mut error, mut offset) = (0, 0);
    // SAFETY: every pointer is live where it is used, and each block is
    // freed once.
    unsafe {
        let general = bits16::general_context_create(
            Some(counted::malloc),
            Some(counted::free),
            ptr::null_mut(),
        );
        let general_copy = bits16::general_context_copy(general);
        let compile_context = bits16::compile_context_create(general_copy);
        let compile_copy = bits16::compile_context_copy(compile_context);
        let tables = bits16::maketables(general);
        assert_eq!(bits16::set_character_tables(compile_copy, tables), 0);
        assert_eq!(bits16::set_newline(compile_copy, PCRE2_NEWLINE_ANY), 0);
        assert_eq!(
            bits16::set_optimize(compile_copy, PCRE2_AUTO_POSSESS_OFF),
            0
        );
        let pattern = wide("(?<n>a+)(?C1)(?C\"s\")(?<m>b)?");
        let code = bits16::compile(
            pattern.as_ptr(),
            PCRE2_ZERO_TERMINATED,
            PCRE2_USE_OFFSET_LIMIT,
            &mut error,
            &mut offset,
            compile_copy,
        );
        assert!(!code.is_null());
        let copy = bits16::code_copy_with_tables(code);
        let mut count = 0u32;
        assert_eq!(
            bits16::callout_enumerate(copy, Some(enumerate), (&raw mut count).cast()),
            0
        );
        assert_eq!(count, 2);
        assert_eq!(
            bits16::jit_compile(copy, PCRE2_JIT_COMPLETE),
            PCRE2_ERROR_JIT_BADOPTION
        );

        let match_context = bits16::match_context_create(general);
        let context = bits16::match_context_copy(match_context);
        assert!(bits16::jit_stack_create(1, 2, general).is_null());
        bits16::jit_stack_assign(context, ptr::null_mut(), ptr::null_mut());
        bits16::jit_free_unused_memory(general);
        bits16::jit_stack_free(ptr::null_mut());
        assert_eq!(bits16::set_offset_limit(context, 4), 0);
        assert_eq!(bits16::set_match_limit(context, 1000), 0);
        assert_eq!(bits16::set_depth_limit(context, 1000), 0);
        assert_eq!(bits16::set_heap_limit(context, 1000), 0);
        assert_eq!(
            bits16::set_recursion_memory_management(context, None, None, ptr::null_mut()),
            0
        );

        let data = bits16::match_data_create_from_pattern(copy, general);
        let subject = wide("xaab");
        assert_eq!(
            bits16::jit_match(copy, subject.as_ptr(), 4, 0, 0, data, context),
            PCRE2_ERROR_JIT_BADOPTION
        );
        assert_eq!(
            bits16::match_(copy, subject.as_ptr(), 4, 0, 0, data, context),
            3
        );
        assert_eq!(bits16::get_startchar(data), 1);
        assert!(bits16::get_match_data_size(data) > 0);
        assert!(bits16::get_match_data_heapframes_size(data) > 0);

        let n = wide("n");
        let m = wide("m");
        let mut length = 0;
        assert_eq!(bits16::substring_length_bynumber(data, 1, &mut length), 0);
        assert_eq!(length, 2);
        assert_eq!(
            bits16::substring_length_byname(data, m.as_ptr(), &mut length),
            0
        );
        assert_eq!(length, 1);
        let mut buffer = [0u16; 8];
        let mut size = buffer.len();
        assert_eq!(
            bits16::substring_copy_bynumber(data, 2, buffer.as_mut_ptr(), &mut size),
            0
        );
        assert_eq!(buffer[..2], [u16::from(b'b'), 0]);
        let mut string = ptr::null_mut();
        assert_eq!(
            bits16::substring_get_bynumber(data, 1, &mut string, &mut length),
            0
        );
        assert_eq!(std::slice::from_raw_parts(string, 3), wide("aa"));
        bits16::substring_free(string);
        assert_eq!(
            bits16::substring_get_byname(data, n.as_ptr(), &mut string, &mut length),
            0
        );
        bits16::substring_free(string);
        assert_eq!(bits16::substring_number_from_name(copy, n.as_ptr()), 1);
        let (mut first, mut last) = (ptr::null(), ptr::null());
        assert_eq!(
            bits16::substring_nametable_scan(copy, n.as_ptr(), &mut first, &mut last),
            3
        );
        // The result is the size of an entry, which has the number of the group, the name and a zero.
        assert_eq!(
            std::slice::from_raw_parts(first, 3),
            [1, u16::from(b'n'), 0]
        );
        assert_eq!(first, last);
        let (mut list, mut lengths) = (ptr::null_mut(), ptr::null_mut());
        assert_eq!(bits16::substring_list_get(data, &mut list, &mut lengths), 0);
        bits16::substring_list_free(list);

        let mut workspace = [0 as c_int; 100];
        assert!(
            bits16::dfa_match(
                copy,
                subject.as_ptr(),
                4,
                0,
                0,
                data,
                context,
                workspace.as_mut_ptr(),
                workspace.len(),
            ) > 0
        );

        assert_eq!(
            bits16::set_substitute_case_callout(context, Some(upper), ptr::null_mut()),
            0
        );
        let replacement = wide("\\U$1");
        let mut output = [0u16; 16];
        let mut length = output.len();
        assert_eq!(
            bits16::substitute(
                copy,
                subject.as_ptr(),
                4,
                0,
                PCRE2_SUBSTITUTE_EXTENDED,
                data,
                context,
                replacement.as_ptr(),
                PCRE2_ZERO_TERMINATED,
                output.as_mut_ptr(),
                &mut length,
            ),
            1
        );
        assert_eq!(output[..length + 1], *wide("xAA"));

        let mut message = [0u16; 64];
        assert!(bits16::get_error_message(PCRE2_ERROR_NOMATCH, message.as_mut_ptr(), 64) > 0);

        let convert_context = bits16::convert_context_create(general);
        let convert_copy = bits16::convert_context_copy(convert_context);
        assert_eq!(bits16::set_glob_escape(convert_copy, u32::from(b'\\')), 0);
        assert_eq!(bits16::set_glob_separator(convert_copy, u32::from(b'/')), 0);
        let glob = wide("*.c");
        let (mut converted, mut converted_length) = (ptr::null_mut(), 0);
        assert_eq!(
            bits16::pattern_convert(
                glob.as_ptr(),
                PCRE2_ZERO_TERMINATED,
                PCRE2_CONVERT_GLOB,
                &mut converted,
                &mut converted_length,
                convert_copy,
            ),
            0
        );
        assert_eq!(*converted.add(converted_length), 0);
        bits16::converted_pattern_free(converted);

        bits16::convert_context_free(convert_copy);
        bits16::convert_context_free(convert_context);
        bits16::match_data_free(data);
        bits16::match_context_free(context);
        bits16::match_context_free(match_context);
        bits16::code_free(copy);
        bits16::code_free(code);
        bits16::maketables_free(general, tables);
        bits16::compile_context_free(compile_copy);
        bits16::compile_context_free(compile_context);
        bits16::general_context_free(general_copy);
        bits16::general_context_free(general);
    }
    assert_eq!(counted::LIVE.load(std::sync::atomic::Ordering::SeqCst), 0);
}

#[test]
fn posix_functions_match_and_report() {
    use crate::exports::posix;
    use crate::posix::RegexT;
    use pcre2_oxide::raw::posix::REG_NOMATCH;
    // SAFETY: the block lives through the test and is freed once.
    unsafe {
        let mut regex: RegexT = std::mem::zeroed();
        assert_eq!(posix::regcomp(&mut regex, c"a(b)c".as_ptr(), 0), 0);
        assert_eq!(regex.re_nsub, 1);
        let mut matches = [pcre2_oxide::raw::posix::RegMatch { rm_so: 0, rm_eo: 0 }; 2];
        assert_eq!(
            posix::regexec(&regex, c"xabc".as_ptr(), 2, matches.as_mut_ptr(), 0),
            0
        );
        assert_eq!((matches[1].rm_so, matches[1].rm_eo), (2, 3));
        assert_eq!(
            posix::regexec(&regex, c"xyz".as_ptr(), 0, ptr::null_mut(), 0),
            REG_NOMATCH
        );
        let mut message = [0 as std::ffi::c_char; 64];
        assert!(posix::regerror(REG_NOMATCH, &regex, message.as_mut_ptr(), 64) > 1);
        posix::regfree(&mut regex);
    }
}

/// Memory functions that note each call with the size of its block and
/// refuse the requests after a count of them. The data of the functions
/// is the trace of a test.
mod traced {
    use std::alloc::{alloc, dealloc, Layout};
    use std::cell::{Cell, RefCell};
    use std::ffi::c_void;
    use std::ptr;

    pub struct Trace {
        events: RefCell<Vec<String>>,
        /// The count of requests that still get a block.
        pub left: Cell<usize>,
        /// Tells for the size of a request whether its block starts one
        /// byte after an aligned address.
        pub odd: Cell<fn(usize) -> bool>,
    }

    /// The room in front of a block for its size and its shift.
    const FRONT: usize = 16;

    impl Trace {
        pub fn new() -> Self {
            Trace {
                events: RefCell::new(Vec::new()),
                left: Cell::new(usize::MAX),
                odd: Cell::new(|_| false),
            }
        }

        pub fn data(&self) -> *mut c_void {
            ptr::from_ref(self).cast_mut().cast()
        }

        /// The calls since the last look, in their order.
        pub fn take(&self) -> String {
            std::mem::take(&mut *self.events.borrow_mut()).join(" ")
        }
    }

    pub unsafe extern "C" fn malloc(size: usize, data: *mut c_void) -> *mut c_void {
        // SAFETY: the data is the trace of the test.
        let trace = unsafe { &*data.cast::<Trace>() };
        if trace.left.get() == 0 {
            trace.events.borrow_mut().push(format!("+{size}!"));
            return ptr::null_mut();
        }
        trace.left.set(trace.left.get() - 1);
        trace.events.borrow_mut().push(format!("+{size}"));
        let shift = usize::from(trace.odd.get()(size));
        // SAFETY: an ordinary allocation with its size and its shift in
        // front.
        unsafe {
            let block = alloc(Layout::from_size_align(size + FRONT + 1, 16).unwrap());
            block.cast::<usize>().write(size);
            block.add(8).cast::<usize>().write(shift);
            block.add(FRONT + shift).cast()
        }
    }

    pub unsafe extern "C" fn free(block: *mut c_void, data: *mut c_void) {
        // SAFETY: the data is the trace of the test, and the block comes
        // from `malloc`.
        unsafe {
            let trace = &*data.cast::<Trace>();
            if block.is_null() {
                trace.events.borrow_mut().push(String::from("-null"));
                return;
            }
            let block = block.cast::<u8>();
            let shift = if block.addr() % 2 == 1 { 1 } else { 0 };
            let start = block.sub(FRONT + shift);
            let size = start.cast::<usize>().read();
            assert_eq!(start.add(8).cast::<usize>().read(), shift);
            trace.events.borrow_mut().push(format!("-{size}"));
            dealloc(
                start,
                Layout::from_size_align(size + FRONT + 1, 16).unwrap(),
            );
        }
    }
}

/// Compiles an 8-bit pattern that must compile.
unsafe fn compiled(
    pattern: &[u8],
    context: *const crate::context::CompileContext,
) -> *mut crate::compile::CodeBlock<u8> {
    let (mut error, mut offset) = (0, 0);
    // SAFETY: the pattern is a slice, and the caller promises the context.
    let code = unsafe {
        bits8::compile(
            pattern.as_ptr(),
            pattern.len(),
            0,
            &mut error,
            &mut offset,
            context,
        )
    };
    assert!(!code.is_null(), "error {error} at {offset}");
    code
}

/// The size of the block of a pattern.
unsafe fn blocksize(code: *const crate::compile::CodeBlock<u8>) -> usize {
    let mut size = 0usize;
    // SAFETY: the caller promises a live pattern.
    assert_eq!(
        unsafe { bits8::pattern_info(code, PCRE2_INFO_SIZE, (&raw mut size).cast()) },
        0
    );
    size
}

/// A substitution that starts from a match of the caller works in a block
/// of its own. The functions of the match context give the block and its
/// frames and take both back, and those of the match data are not called,
/// pcre2_substitute().
#[test]
fn a_substitution_from_a_match_works_in_a_block_of_its_own() {
    let (of_context, of_data) = (traced::Trace::new(), traced::Trace::new());
    // SAFETY: every pointer is live where it is used, and each block is
    // freed once.
    unsafe {
        let general = |trace: &traced::Trace| {
            bits8::general_context_create(Some(traced::malloc), Some(traced::free), trace.data())
        };
        let (context_general, data_general) = (general(&of_context), general(&of_data));
        let context = bits8::match_context_create(context_general);
        let data = bits8::match_data_create(4, data_general);
        let code = compiled(b"(a)(b?)", ptr::null());
        let subject = b"xa.ab";
        assert_eq!(
            bits8::match_(code, subject.as_ptr(), 5, 0, 0, data, ptr::null()),
            3
        );
        of_context.take();
        of_data.take();

        let size = bits8::get_match_data_size(data);
        let block = || std::slice::from_raw_parts(data.cast::<u8>(), size).to_vec();
        let before = block();
        let mut buffer = [0u8; 16];
        let mut length = buffer.len();
        let rc = bits8::substitute(
            code,
            subject.as_ptr(),
            5,
            0,
            PCRE2_SUBSTITUTE_MATCHED | PCRE2_SUBSTITUTE_GLOBAL,
            data,
            context,
            b"<$1$2>".as_ptr(),
            6,
            buffer.as_mut_ptr(),
            &mut length,
        );
        assert_eq!((rc, &buffer[..length]), (2, &b"x<a>.<ab>"[..]));
        // The block has the size of the match data, which with 64 bits is
        // 120 bytes and 16 for each of its 4 pairs. The match data stays as
        // it was.
        if cfg!(target_pointer_width = "64") {
            assert_eq!(size, 184);
        }
        assert_eq!(of_data.take(), "");
        let events = of_context.take();
        let frames = events
            .strip_prefix(format!("+{size} -null +").as_str())
            .and_then(|rest| rest.strip_suffix(format!(" -{size}").as_str()))
            .and_then(|rest| rest.split_once(" -"));
        assert!(
            frames.is_some_and(|(asked, back)| asked == back),
            "{events}"
        );
        assert_eq!(block(), before);

        // Without memory for the block the substitution fails.
        of_context.left.set(0);
        let rc = bits8::substitute(
            code,
            subject.as_ptr(),
            5,
            0,
            PCRE2_SUBSTITUTE_MATCHED,
            data,
            context,
            b"-".as_ptr(),
            1,
            buffer.as_mut_ptr(),
            &mut length,
        );
        assert_eq!(rc, PCRE2_ERROR_NOMEMORY);
        assert_eq!(
            (of_context.take(), of_data.take()),
            (format!("+{size}!"), String::new())
        );

        bits8::match_data_free(data);
        bits8::match_context_free(context);
        bits8::code_free(code);
        bits8::general_context_free(data_general);
        bits8::general_context_free(context_general);
    }
}

/// The requests of the lines `copy` and `serialize` of
/// tests/original_memory.txt, which the original makes for these calls.
#[test]
#[cfg_attr(
    not(target_pointer_width = "64"),
    ignore = "the sizes are those of the original with 64 bits"
)]
fn patterns_copies_and_serialized_data_take_the_requests_of_the_original() {
    let trace = traced::Trace::new();
    // SAFETY: every pointer is live where it is used, and each block is
    // freed once.
    unsafe {
        let general =
            bits8::general_context_create(Some(traced::malloc), Some(traced::free), trace.data());
        let context = bits8::compile_context_create(general);
        assert_eq!(trace.take(), "+24 +88");
        let code = compiled(b"(a)(b)c|d+", context);
        assert_eq!(trace.take(), "+186");
        let other = compiled(b"(?:a|b)+c", context);
        assert_eq!(trace.take(), "+174");

        let copy = bits8::code_copy(code);
        assert_eq!(trace.take(), "+186");
        let with_tables = bits8::code_copy_with_tables(code);
        assert_eq!(trace.take(), "+186 +1096");
        let copy_of_copy = bits8::code_copy(with_tables);
        assert_eq!(trace.take(), "+186");
        // The tables go back with the last pattern that uses them.
        bits8::code_free(with_tables);
        assert_eq!(trace.take(), "-186");
        bits8::code_free(copy_of_copy);
        assert_eq!(trace.take(), "-1096 -186");
        bits8::code_free(copy);
        assert_eq!(trace.take(), "-186");
        trace.left.set(0);
        assert!(bits8::code_copy(code).is_null());
        assert!(bits8::code_copy_with_tables(code).is_null());
        assert_eq!(trace.take(), "+186! +186!");
        trace.left.set(1);
        assert!(bits8::code_copy_with_tables(code).is_null());
        assert_eq!(trace.take(), "+186 +1096! -186");
        trace.left.set(usize::MAX);

        let codes = [code.cast_const(), other.cast_const()];
        let (mut bytes, mut size) = (ptr::null_mut(), 0);
        trace.left.set(0);
        assert_eq!(
            bits8::serialize_encode(codes.as_ptr(), 2, &mut bytes, &mut size, general),
            PCRE2_ERROR_NOMEMORY
        );
        trace.left.set(usize::MAX);
        assert_eq!(
            bits8::serialize_encode(codes.as_ptr(), 2, &mut bytes, &mut size, general),
            2
        );
        assert_eq!(size, 16 + 1088 + 186 + 174);
        assert_eq!(trace.take(), "+1488! +1488");

        let mut decoded = [ptr::null_mut(); 2];
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 2, bytes, general),
            2
        );
        assert_eq!(trace.take(), "+1096 +186 +174");
        bits8::code_free(decoded[0]);
        assert_eq!(trace.take(), "-186");
        bits8::code_free(decoded[1]);
        assert_eq!(trace.take(), "-1096 -174");
        // A request that fails gives back the tables and then the patterns
        // that were made, and clears their places.
        for (budget, events) in [
            (0, "+1096!"),
            (1, "+1096 +186! -1096"),
            (2, "+1096 +186 +174! -1096 -186"),
        ] {
            trace.left.set(budget);
            assert_eq!(
                bits8::serialize_decode(decoded.as_mut_ptr(), 2, bytes, general),
                PCRE2_ERROR_NOMEMORY
            );
            assert_eq!(trace.take(), events);
            assert!(budget < 2 || decoded[0].is_null());
        }
        trace.left.set(usize::MAX);
        // Without a context the patterns are blocks of the C library.
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 2, bytes, ptr::null()),
            2
        );
        bits8::code_free(decoded[0]);
        bits8::code_free(decoded[1]);
        assert_eq!(trace.take(), "");
        bits8::serialize_free(bytes);
        bits8::code_free(other);
        bits8::code_free(code);
        bits8::code_free(ptr::null_mut());
        bits8::compile_context_free(context);
        bits8::general_context_free(general);
        assert_eq!(trace.take(), "-1488 -174 -186 -88 -24");
    }
}

/// The fields of `pcre2_real_code` that a program may read from the block
/// are at the offsets of the original, and serialized data has the blocks
/// of its patterns.
#[test]
#[cfg_attr(
    not(target_pointer_width = "64"),
    ignore = "the sizes are those of the original with 64 bits"
)]
fn pattern_is_a_block_in_the_layout_of_the_original() {
    use pcre2_oxide::raw::internal::{MAGIC_NUMBER, PCRE2_DEREF_TABLES, TABLES_LENGTH};
    let trace = traced::Trace::new();
    // SAFETY: every pointer is live where it is used, each block is freed
    // once, and the offsets lie inside the blocks.
    unsafe {
        let general =
            bits8::general_context_create(Some(traced::malloc), Some(traced::free), trace.data());
        let context = bits8::compile_context_create(general);
        let tables = bits8::maketables(general);
        assert_eq!(bits8::set_character_tables(context, tables), 0);
        trace.take();
        let code = compiled(b"(?<n>a)\\w[b-d]", context);
        let size = blocksize(code);
        assert_eq!(trace.take(), format!("+{size}"));
        let block = code.cast::<u8>();
        let word = |at: usize| block.add(at).cast::<u32>().read();
        let half = |at: usize| block.add(at).cast::<u16>().read();

        assert_eq!(
            block.add(16).cast::<*mut std::ffi::c_void>().read(),
            trace.data()
        );
        assert_eq!(block.add(24).cast::<*const u8>().read(), tables);
        assert!(block.add(32).cast::<*const u8>().read().is_null());
        assert_eq!(block.add(72).cast::<usize>().read(), size);
        assert_eq!(word(88), MAGIC_NUMBER);
        assert_eq!(word(104) & 7, 1);
        assert_eq!((half(136), half(140), half(142)), (1, 4, 1));
        // The padding at the end of the header is set.
        assert_eq!(word(148), 0xcdcd_cdcd);
        let mut names = ptr::null::<u8>();
        bits8::pattern_info(code, PCRE2_INFO_NAMETABLE, (&raw mut names).cast());
        assert_eq!(names, block.add(152).cast_const());
        assert_eq!(std::slice::from_raw_parts(names, 4), [0, 1, b'n', 0]);
        let mut bitmap = ptr::null::<u8>();
        bits8::pattern_info(code, PCRE2_INFO_FIRSTBITMAP, (&raw mut bitmap).cast());
        assert!(bitmap.is_null() || bitmap == block.add(40).cast_const());
        let code_start = block.add(80).cast::<usize>().read();
        assert_eq!(code_start, 152 + 4);

        // The data has the tables and the block with its pointers cleared.
        let codes = [code.cast_const()];
        let (mut bytes, mut data_size) = (ptr::null_mut(), 0);
        assert_eq!(
            bits8::serialize_encode(codes.as_ptr(), 1, &mut bytes, &mut data_size, general),
            1
        );
        assert_eq!(data_size, 16 + TABLES_LENGTH + size);
        let data = std::slice::from_raw_parts(bytes, data_size);
        let after_pointers = std::slice::from_raw_parts(block.add(40), size - 40);
        assert_eq!(
            data[16..16 + TABLES_LENGTH],
            *std::slice::from_raw_parts(tables, TABLES_LENGTH)
        );
        assert_eq!(data[16 + TABLES_LENGTH..][..40], [0; 40]);
        assert_eq!(data[16 + TABLES_LENGTH + 40..], *after_pointers);

        // A decoded pattern is the block of the data with tables of its
        // own, which count the patterns that use them.
        trace.take();
        let mut decoded = [ptr::null_mut(); 1];
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 1, bytes, general),
            1
        );
        let twin = decoded[0].cast::<u8>();
        let twin_tables = twin.add(24).cast::<*const u8>().read();
        assert_ne!(twin_tables, tables);
        let count = || {
            twin_tables
                .add(TABLES_LENGTH)
                .cast::<usize>()
                .read_unaligned()
        };
        assert_eq!(count(), 1);
        assert_eq!(
            twin.add(104).cast::<u32>().read(),
            word(104) | PCRE2_DEREF_TABLES
        );
        assert_eq!(
            *std::slice::from_raw_parts(twin.add(108), size - 108),
            after_pointers[68..]
        );
        let copy = bits8::code_copy(decoded[0]);
        assert_eq!(count(), 2);
        bits8::code_free(decoded[0]);
        assert_eq!(count(), 1);
        assert_eq!(trace.take(), format!("+1096 +{size} +{size} -{size}"));
        // The copy matches with the tables that outlive the first pattern.
        let data_block = bits8::match_data_create_from_pattern(copy, ptr::null());
        assert_eq!(
            bits8::match_(copy, b"xa_c".as_ptr(), 4, 0, 0, data_block, ptr::null()),
            2
        );
        bits8::match_data_free(data_block);
        trace.take();
        bits8::code_free(copy);
        assert_eq!(trace.take(), format!("-1096 -{size}"));

        // Patterns with other tables, of another width and blocks that are
        // no patterns are refused.
        let plain = compiled(b"a", ptr::null());
        let wide = bits16::compile([0x61u16].as_ptr(), 1, 0, &mut 0, &mut 0, ptr::null());
        let zeros = [0u64; 32];
        let mut unused = ptr::null_mut();
        for (second, error) in [
            (plain.cast_const(), PCRE2_ERROR_MIXEDTABLES),
            (wide.cast_const().cast(), PCRE2_ERROR_BADMODE),
            (zeros.as_ptr().cast(), PCRE2_ERROR_BADMAGIC),
            (ptr::null(), PCRE2_ERROR_NULL),
        ] {
            let codes = [code.cast_const(), second];
            assert_eq!(
                bits8::serialize_encode(codes.as_ptr(), 2, &mut unused, &mut data_size, general),
                error
            );
        }
        assert_eq!(trace.take(), "");
        bits16::code_free(wide);
        bits8::code_free(plain);

        // `PCRE2_JIT_INVALID_UTF` is kept in the options of the block.
        assert_eq!(word(96) & PCRE2_MATCH_INVALID_UTF, 0);
        bits8::jit_compile(code, PCRE2_JIT_INVALID_UTF);
        assert_eq!(word(96) & PCRE2_MATCH_INVALID_UTF, PCRE2_MATCH_INVALID_UTF);

        bits8::serialize_free(bytes);
        bits8::code_free(code);
        bits8::maketables_free(general, tables);
        bits8::compile_context_free(context);
        bits8::general_context_free(general);
    }
}

/// Damaged data gives no pattern and leaves no block behind. The blocks go
/// back in the order of the original.
#[test]
#[cfg_attr(
    not(all(target_pointer_width = "64", target_endian = "little")),
    ignore = "the sizes and bytes are those of a 64-bit little-endian machine"
)]
fn damaged_serialized_data_is_refused_with_its_blocks_given_back() {
    const TABLES_END: usize = 16 + 1088;
    let trace = traced::Trace::new();
    // SAFETY: every pointer is live where it is used, each block is freed
    // once, and the offsets lie inside the data.
    unsafe {
        let general =
            bits8::general_context_create(Some(traced::malloc), Some(traced::free), trace.data());
        let first = compiled(b"(a)b", ptr::null());
        let second = compiled(b"c+", ptr::null());
        let (first_size, second_size) = (blocksize(first), blocksize(second));
        let codes = [first.cast_const(), second.cast_const()];
        let (mut bytes, mut size) = (ptr::null_mut(), 0);
        assert_eq!(
            bits8::serialize_encode(codes.as_ptr(), 2, &mut bytes, &mut size, ptr::null()),
            2
        );
        bits8::code_free(first);
        bits8::code_free(second);
        trace.take();

        let second_at = TABLES_END + first_size;
        let code_start = bytes.add(second_at + 80).cast::<usize>().read_unaligned();
        let both = format!("+1096 +{first_size} +{second_size} -{second_size} -1096 -{first_size}");
        let cases = [
            // A block that is no larger than its header gets no memory.
            (TABLES_END + 72, 152u8, "+1096 -1096".to_string()),
            // The magic number and the size of an entry of a name.
            (
                TABLES_END + 88,
                0,
                format!("+1096 +{first_size} -{first_size} -1096"),
            ),
            (second_at + 141, 1, both.clone()),
            // The code starts before the end of the header.
            (second_at + 80, 100, both.clone()),
            // An opcode that the library does not have.
            (second_at + code_start, 0xff, both),
        ];
        for (at, value, events) in cases {
            let saved = bytes.add(at).read();
            bytes.add(at).write(value);
            let mut decoded = [ptr::null_mut(); 2];
            assert_eq!(
                bits8::serialize_decode(decoded.as_mut_ptr(), 2, bytes, general),
                PCRE2_ERROR_BADSERIALIZEDDATA,
                "byte {at}"
            );
            assert_eq!(trace.take(), events, "byte {at}");
            assert!(decoded[0].is_null() && decoded[1].is_null());
            bytes.add(at).write(saved);
        }
        let mut decoded = [ptr::null_mut(); 2];
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 2, bytes, general),
            2
        );
        bits8::code_free(decoded[1]);
        bits8::code_free(decoded[0]);
        bits8::serialize_free(bytes);
        bits8::general_context_free(general);
        assert_eq!(
            trace.take(),
            format!("+1096 +{first_size} +{second_size} -{second_size} -1096 -{first_size} -24")
        );
    }
}

/// Memory of the caller that is not aligned for `pcre2_real_code` counts
/// as no memory, and the block goes back at once. The tables of a pattern
/// need no alignment.
#[test]
#[cfg_attr(
    not(target_pointer_width = "64"),
    ignore = "the sizes are those of the original with 64 bits"
)]
fn pattern_blocks_that_are_not_aligned_go_back_at_once() {
    let trace = traced::Trace::new();
    // SAFETY: every pointer is live where it is used, and each block is
    // freed once.
    unsafe {
        let general =
            bits8::general_context_create(Some(traced::malloc), Some(traced::free), trace.data());
        let context = bits8::compile_context_create(general);
        let code = compiled(b"(a)(b)c|d+", context);
        let codes = [code.cast_const()];
        let (mut bytes, mut size) = (ptr::null_mut(), 0);
        assert_eq!(
            bits8::serialize_encode(codes.as_ptr(), 1, &mut bytes, &mut size, general),
            1
        );
        trace.take();

        trace.odd.set(|_| true);
        let (mut error, mut offset) = (0, 7);
        let refused = bits8::compile(
            b"(a)(b)c|d+".as_ptr(),
            10,
            0,
            &mut error,
            &mut offset,
            context,
        );
        assert!(refused.is_null());
        assert_eq!((error, offset), (121, 0));
        assert_eq!(trace.take(), "+186 -186");
        assert!(bits8::code_copy(code).is_null());
        assert_eq!(trace.take(), "+186 -186");
        let mut decoded = [ptr::null_mut(); 1];
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 1, bytes, general),
            PCRE2_ERROR_NOMEMORY
        );
        assert_eq!(trace.take(), "+1096 +186 -186 -1096");

        // The count of the patterns after the tables is read and written
        // byte by byte.
        trace.odd.set(|size| size == 1096);
        let copy = bits8::code_copy_with_tables(code);
        let twin = bits8::code_copy(copy);
        bits8::code_free(copy);
        bits8::code_free(twin);
        assert_eq!(trace.take(), "+186 +1096 +186 -186 -1096 -186");
        assert_eq!(
            bits8::serialize_decode(decoded.as_mut_ptr(), 1, bytes, general),
            1
        );
        bits8::code_free(decoded[0]);
        assert_eq!(trace.take(), "+1096 +186 -1096 -186");

        bits8::serialize_free(bytes);
        bits8::code_free(code);
        bits8::compile_context_free(context);
        bits8::general_context_free(general);
    }
}

/// The POSIX functions keep a pattern and a block for its matches of the
/// 8-bit library, as the original does.
#[test]
fn posix_functions_use_the_blocks_of_the_library() {
    use crate::exports::posix;
    use crate::posix::RegexT;
    use pcre2_oxide::raw::posix::{RegMatch, REG_INVARG, REG_NOSUB, REG_STARTEND};
    // SAFETY: the blocks live through the test, and each is freed once.
    unsafe {
        let mut regex: RegexT = std::mem::zeroed();
        assert_eq!(posix::regcomp(&mut regex, c"(b)(c)?".as_ptr(), 0), 0);
        assert_eq!((regex.re_nsub, regex.re_erroffset), (2, usize::MAX));
        assert_eq!(bits8::get_ovector_count(regex.re_match_data), 3);
        let mut captures = 0u32;
        assert_eq!(
            bits8::pattern_info(
                regex.re_pcre2_code,
                PCRE2_INFO_CAPTURECOUNT,
                (&raw mut captures).cast()
            ),
            0
        );
        assert_eq!(captures, 2);

        // The start moves the string, and the offsets count from its start.
        let mut matches = [RegMatch { rm_so: 2, rm_eo: 5 }; 4];
        let exec = |regex: &RegexT, matches: &mut [RegMatch; 4], flags| {
            posix::regexec(regex, c"abxbcb".as_ptr(), 4, matches.as_mut_ptr(), flags)
        };
        assert_eq!(exec(&regex, &mut matches, REG_STARTEND), 0);
        let pairs = matches.map(|entry| (entry.rm_so, entry.rm_eo));
        assert_eq!(pairs, [(3, 5), (3, 4), (4, 5), (-1, -1)]);
        matches[0] = RegMatch { rm_so: 5, rm_eo: 2 };
        assert_eq!(exec(&regex, &mut matches, REG_STARTEND), REG_INVARG);
        matches[0] = RegMatch {
            rm_so: -1,
            rm_eo: 2,
        };
        assert_eq!(exec(&regex, &mut matches, REG_STARTEND), REG_INVARG);
        assert_eq!(
            posix::regexec(&regex, c"b".as_ptr(), 4, ptr::null_mut(), REG_STARTEND),
            REG_INVARG
        );
        assert_eq!(
            posix::regexec(&regex, ptr::null(), 0, ptr::null_mut(), 0),
            REG_INVARG
        );
        posix::regfree(&mut regex);
        assert!(regex.re_pcre2_code.is_null() && regex.re_match_data.is_null());
        // A block without a pattern is refused and freed again.
        assert_eq!(
            posix::regexec(&regex, c"b".as_ptr(), 0, ptr::null_mut(), 0),
            REG_INVARG
        );
        posix::regfree(&mut regex);

        // A failed compilation leaves no blocks and the offset of the error.
        assert_ne!(posix::regcomp(&mut regex, c"a(b".as_ptr(), 0), 0);
        assert!(regex.re_pcre2_code.is_null() && regex.re_match_data.is_null());
        assert_eq!(regex.re_erroffset, 3);

        // With `REG_NOSUB` no offsets are written.
        assert_eq!(posix::regcomp(&mut regex, c"b".as_ptr(), REG_NOSUB), 0);
        let mut untouched = [RegMatch { rm_so: 7, rm_eo: 7 }; 4];
        assert_eq!(exec(&regex, &mut untouched, 0), 0);
        assert_eq!(untouched[0], RegMatch { rm_so: 7, rm_eo: 7 });
        posix::regfree(&mut regex);
    }
}

/// The POSIX functions refuse null arguments and unknown flags with
/// `REG_INVARG`, pcre2posix.c.
#[test]
fn posix_functions_refuse_bad_arguments() {
    use crate::exports::posix;
    use crate::posix::RegexT;
    use pcre2_oxide::raw::posix::{RegMatch, REG_ICASE, REG_INVARG, REG_NOTBOL, REG_PEND};
    // SAFETY: the blocks live through the test, and each is freed once.
    unsafe {
        let pattern = c"ab".as_ptr();
        assert_eq!(posix::regcomp(ptr::null_mut(), pattern, 0), REG_INVARG);
        posix::regfree(ptr::null_mut());

        // A refused call clears the block, and so leaves nothing to free.
        let mut regex: RegexT = std::mem::zeroed();
        regex.re_nsub = 9;
        regex.re_erroffset = 9;
        regex.re_cflags = 9;
        assert_eq!(posix::regcomp(&mut regex, ptr::null(), 0), REG_INVARG);
        assert!(regex.re_pcre2_code.is_null() && regex.re_match_data.is_null());
        assert_eq!(
            (regex.re_nsub, regex.re_erroffset, regex.re_cflags),
            (0, usize::MAX, 0)
        );
        assert_eq!(posix::regcomp(&mut regex, pattern, REG_NOTBOL), REG_INVARG);
        assert_eq!(posix::regcomp(&mut regex, pattern, 1 << 20), REG_INVARG);
        assert!(regex.re_pcre2_code.is_null());

        // With `REG_PEND` the end is needed and may not come before the
        // start. Without it, the end is cleared.
        regex.re_endp = ptr::null();
        assert_eq!(posix::regcomp(&mut regex, pattern, REG_PEND), REG_INVARG);
        regex.re_endp = pattern.wrapping_sub(1);
        assert_eq!(posix::regcomp(&mut regex, pattern, REG_PEND), REG_INVARG);
        assert_eq!(posix::regcomp(&mut regex, pattern, 0), 0);
        assert!(regex.re_endp.is_null());

        let mut matches = [RegMatch { rm_so: 0, rm_eo: 0 }; 1];
        let string = c"xab".as_ptr();
        assert_eq!(
            posix::regexec(ptr::null(), string, 1, matches.as_mut_ptr(), 0),
            REG_INVARG
        );
        assert_eq!(
            posix::regexec(&regex, string, 1, matches.as_mut_ptr(), REG_ICASE),
            REG_INVARG
        );
        assert_eq!(
            posix::regexec(&regex, string, 1, matches.as_mut_ptr(), 0),
            0
        );
        assert_eq!(matches[0], RegMatch { rm_so: 1, rm_eo: 3 });
        // A block with only one of the two parts is refused.
        let match_data = regex.re_match_data;
        regex.re_match_data = ptr::null_mut();
        assert_eq!(
            posix::regexec(&regex, string, 0, ptr::null_mut(), 0),
            REG_INVARG
        );
        regex.re_match_data = match_data;
        posix::regfree(&mut regex);
    }
}

/// The allocator of Rust for the tests, which counts the requests of each
/// thread.
pub(crate) struct Counting;

// The count of the thread, made in a const block.
#[allow(clippy::missing_const_for_thread_local)]
mod count {
    use std::cell::Cell;
    thread_local! {
        pub static REQUESTS: Cell<usize> = const { Cell::new(0) };
    }
}

/// The count of requests to the allocator of Rust on this thread so far.
fn rust_requests() -> usize {
    count::REQUESTS.with(Cell::get)
}

fn note_request() {
    // A thread that ends has no count any more.
    let _ = count::REQUESTS.try_with(|requests| requests.set(requests.get() + 1));
}

// SAFETY: every call goes to the system allocator with its arguments.
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
        note_request();
        // SAFETY: the caller keeps the rules of `alloc`.
        unsafe { std::alloc::System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: std::alloc::Layout) -> *mut u8 {
        note_request();
        // SAFETY: the caller keeps the rules of `alloc_zeroed`.
        unsafe { std::alloc::System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: std::alloc::Layout, size: usize) -> *mut u8 {
        note_request();
        // SAFETY: the caller keeps the rules of `realloc`.
        unsafe { std::alloc::System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: std::alloc::Layout) {
        // SAFETY: the caller keeps the rules of `dealloc`.
        unsafe { std::alloc::System.dealloc(ptr, layout) }
    }
}

/// The bytes of a string in hex, or none for a hyphen.
fn hex(text: &str) -> Vec<u8> {
    if text == "-" {
        return Vec::new();
    }
    (0..text.len() / 2)
        .map(|at| u8::from_str_radix(&text[2 * at..2 * at + 2], 16).expect("hex digits"))
        .collect()
}

/// A corpus of the results of the original in `tests` of the workspace, or
/// `None` in an unpacked package, which has no corpora. Inside the
/// workspace a missing corpus is an error of the test.
fn corpus(name: &str) -> Option<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if !root.join("tests/PASSING.txt").is_file() {
        return None;
    }
    let path = root.join("tests").join(name);
    Some(std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display())))
}

/// The patterns of the test files with the options they compile with,
/// from the corpus that `maint/original_code.py` writes.
fn corpus_patterns() -> Option<Vec<(u32, Vec<u8>)>> {
    let corpus = corpus("original_code.txt")?;
    let patterns = corpus
        .lines()
        .map(|line| {
            let mut fields = line.split(' ');
            let options = fields.next().expect("options");
            let options = u32::from_str_radix(options, 16).expect("hex options");
            let pattern = fields.next().expect("a pattern");
            (options, hex(pattern))
        })
        .collect();
    Some(patterns)
}

// The original takes all memory of a compilation from the memory functions
// of the caller. The port takes none from the allocator of Rust either, in
// every width, for the patterns that compile and for the ones that fail.
#[test]
#[cfg_attr(miri, ignore = "the corpus is too long for Miri")]
fn compiling_and_freeing_take_no_memory_of_rust() {
    let Some(patterns) = corpus_patterns() else {
        return;
    };
    assert_eq!(patterns.len(), 4426);
    let (mut error, mut offset) = (0, 0);
    for (options, pattern) in &patterns {
        let wide: Vec<u16> = pattern.iter().map(|&unit| u16::from(unit)).collect();
        let wider: Vec<u32> = pattern.iter().map(|&unit| u32::from(unit)).collect();
        let before = rust_requests();
        // SAFETY: the patterns have their lengths and the pointers are valid.
        unsafe {
            let code = bits8::compile(
                pattern.as_ptr(),
                pattern.len(),
                *options,
                &mut error,
                &mut offset,
                ptr::null(),
            );
            bits8::code_free(code);
            let code = bits16::compile(
                wide.as_ptr(),
                wide.len(),
                *options,
                &mut error,
                &mut offset,
                ptr::null(),
            );
            bits16::code_free(code);
            let code = bits32::compile(
                wider.as_ptr(),
                wider.len(),
                *options,
                &mut error,
                &mut offset,
                ptr::null(),
            );
            bits32::code_free(code);
        }
        let requests = rust_requests() - before;
        let pattern = String::from_utf8_lossy(pattern);
        assert_eq!(requests, 0, "{options:x} {pattern}");
    }
}

// Encoding and decoding patterns take all their memory from the memory
// functions as well, and the check of the decoded code takes none from
// Rust.
#[test]
#[cfg_attr(miri, ignore = "the corpus is too long for Miri")]
fn serializing_takes_no_memory_of_rust() {
    let (mut error, mut offset) = (0, 0);
    let (mut compiled, mut decoded) = (0, 0);
    let Some(patterns) = corpus_patterns() else {
        return;
    };
    for (options, pattern) in patterns {
        // SAFETY: the pattern has its length and the pointers are valid.
        let code = unsafe {
            bits8::compile(
                pattern.as_ptr(),
                pattern.len(),
                options,
                &mut error,
                &mut offset,
                ptr::null(),
            )
        };
        if code.is_null() {
            continue;
        }
        compiled += 1;
        let before = rust_requests();
        // SAFETY: the pattern is live and the pointers are valid.
        unsafe {
            let codes = [code.cast_const()];
            let (mut bytes, mut size) = (ptr::null_mut(), 0);
            let count =
                bits8::serialize_encode(codes.as_ptr(), 1, &mut bytes, &mut size, ptr::null());
            assert_eq!(count, 1);
            let mut back = [ptr::null_mut()];
            if bits8::serialize_decode(back.as_mut_ptr(), 1, bytes, ptr::null()) == 1 {
                decoded += 1;
            }
            bits8::code_free(back[0]);
            bits8::serialize_free(bytes);
            bits8::code_free(code);
        }
        let requests = rust_requests() - before;
        assert_eq!(
            requests,
            0,
            "{options:x} {}",
            String::from_utf8_lossy(&pattern)
        );
    }
    assert_eq!(decoded, compiled);
}

mod guard_calls {
    use std::ffi::{c_int, c_void};

    use crate::matcher::CalloutBlockC;
    use crate::substitute::SubstituteCalloutBlockC;

    pub unsafe extern "C" fn callout(_: *mut CalloutBlockC<u8>, _: *mut c_void) -> c_int {
        0
    }

    pub unsafe extern "C" fn substitute_callout(
        _: *mut SubstituteCalloutBlockC<u8>,
        _: *mut c_void,
    ) -> c_int {
        0
    }

    /// Leaves the case of the text as it is.
    pub unsafe extern "C" fn case_callout(
        input: *const u8,
        length: usize,
        output: *mut u8,
        room: usize,
        _: c_int,
        _: *mut c_void,
    ) -> usize {
        if length <= room {
            // SAFETY: the library passes the text and the room, which can
            // overlap, as in the original.
            unsafe { std::ptr::copy(input, output, length) };
        }
        length
    }

    pub unsafe extern "C" fn stack_guard(_: u32, _: *mut c_void) -> c_int {
        0
    }
}

/// A compile context with the guard and the tables of a caller, and a
/// match context with each callout, for the guards of the calls below.
fn caller_contexts() -> (
    *mut crate::context::CompileContext,
    *mut crate::context::MatchContext<u8>,
) {
    // SAFETY: the contexts are new, and the tables of the library live as
    // long as the program.
    unsafe {
        let ccontext = bits8::compile_context_create(ptr::null());
        bits8::set_compile_recursion_guard(
            ccontext,
            Some(guard_calls::stack_guard),
            ptr::null_mut(),
        );
        bits8::set_character_tables(
            ccontext,
            pcre2_oxide::raw::internal::DEFAULT_TABLES.as_ptr(),
        );
        let mcontext = bits8::match_context_create(ptr::null());
        bits8::set_callout(mcontext, Some(guard_calls::callout), ptr::null_mut());
        bits8::set_substitute_callout(
            mcontext,
            Some(guard_calls::substitute_callout),
            ptr::null_mut(),
        );
        bits8::set_substitute_case_callout(
            mcontext,
            Some(guard_calls::case_callout),
            ptr::null_mut(),
        );
        (ccontext, mcontext)
    }
}

/// Runs the matches of a corpus of `maint/original_match.py` or
/// `maint/original_dfa.py`, each pattern compiled with the contexts of
/// `caller_contexts`, and gives the number of requests to the allocator
/// of Rust that compiling, matching and freeing made.
fn corpus_requests(corpus: &str, dfa: bool) -> usize {
    let (ccontext, mcontext) = caller_contexts();
    let mut workspace = vec![0 as c_int; 1000];
    let (mut error, mut offset) = (0, 0);
    let mut code = ptr::null_mut();
    let mut match_data = ptr::null_mut();
    let mut requests = 0;
    for line in corpus.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        // SAFETY: the strings have their lengths, and each block is freed
        // once.
        unsafe {
            match fields[0] {
                "P" => {
                    bits8::match_data_free(match_data);
                    bits8::code_free(code);
                    let options = u32::from_str_radix(fields[1], 16).expect("hex options");
                    let pattern = hex(fields[2]);
                    let before = rust_requests();
                    code = bits8::compile(
                        pattern.as_ptr(),
                        pattern.len(),
                        options,
                        &mut error,
                        &mut offset,
                        ccontext,
                    );
                    requests += rust_requests() - before;
                    match_data = bits8::match_data_create_from_pattern(code, ptr::null());
                }
                "S" if !code.is_null() => {
                    let options = u32::from_str_radix(fields[1], 16).expect("hex options");
                    let start: usize = fields[2].parse().expect("an offset");
                    let subject = hex(fields[3]);
                    let before = rust_requests();
                    if dfa {
                        bits8::dfa_match(
                            code,
                            subject.as_ptr(),
                            subject.len(),
                            start,
                            options,
                            match_data,
                            mcontext,
                            workspace.as_mut_ptr(),
                            workspace.len(),
                        );
                    } else {
                        bits8::match_(
                            code,
                            subject.as_ptr(),
                            subject.len(),
                            start,
                            options,
                            match_data,
                            mcontext,
                        );
                    }
                    requests += rust_requests() - before;
                }
                _ => {}
            }
        }
    }
    // SAFETY: the blocks are live.
    unsafe {
        bits8::match_data_free(match_data);
        bits8::code_free(code);
        bits8::compile_context_free(ccontext);
        bits8::match_context_free(mcontext);
    }
    requests
}

// The original takes all memory of a match from the memory functions of
// the caller, and so does the port, with the callouts, the guard and the
// tables of the caller.
#[test]
#[cfg_attr(miri, ignore = "the corpus is too long for Miri")]
fn matching_takes_no_memory_of_rust() {
    let Some(corpus) = corpus("original_match.txt") else {
        return;
    };
    assert_eq!(corpus_requests(&corpus, false), 0);
}

/// A long search looks for the texts that every match has.
#[test]
fn a_long_search_takes_no_memory_of_rust() {
    let text = |text: &str| text.bytes().map(|b| format!("{b:02x}")).collect::<String>();
    let subject = text(&"12 ab 7m ".repeat(2000));
    let corpus: String = [r"\d+ms", r"\d(?:abc|xyz)", r"(\d)\1(?:ab|cd)?ms"]
        .iter()
        .map(|pattern| format!("P 0 {}\nS 0 0 {subject}\n", text(pattern)))
        .collect();
    assert_eq!(corpus_requests(&corpus, false), 0);
}

#[test]
#[cfg_attr(miri, ignore = "the corpus is too long for Miri")]
fn dfa_matching_takes_no_memory_of_rust() {
    let Some(corpus) = corpus("original_dfa.txt") else {
        return;
    };
    assert_eq!(corpus_requests(&corpus, true), 0);
}

// A substitution takes its memory from the memory functions too, with its
// own match data or with that of the caller, and with each callout.
#[test]
#[cfg_attr(miri, ignore = "the corpus is too long for Miri")]
fn substituting_takes_no_memory_of_rust() {
    let Some(corpus) = corpus("original_substitute.txt") else {
        return;
    };
    let (ccontext, mcontext) = caller_contexts();
    let (mut error, mut offset) = (0, 0);
    let mut replacements = Vec::new();
    let mut code = ptr::null_mut();
    let mut subject = Vec::new();
    let mut buffer = vec![0u8; 4096];
    let mut runs = 0;
    for line in corpus.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        // SAFETY: the strings have their lengths, the buffer has the room
        // that is passed, and each block is freed once.
        unsafe {
            match fields[0] {
                "T" => replacements.push(hex(fields[1])),
                "P" => {
                    bits8::code_free(code);
                    let options = u32::from_str_radix(fields[1], 16).expect("hex options");
                    let pattern = hex(fields[2]);
                    code = bits8::compile(
                        pattern.as_ptr(),
                        pattern.len(),
                        options,
                        &mut error,
                        &mut offset,
                        ccontext,
                    );
                }
                "S" => subject = hex(fields[1]),
                "R" if !code.is_null() => {
                    let replacement: &Vec<u8> = &replacements[fields[1].parse::<usize>().unwrap()];
                    let options = u32::from_str_radix(fields[2], 16).expect("hex options");
                    let room: usize = fields[3].parse().expect("a size");
                    let match_data = bits8::match_data_create_from_pattern(code, ptr::null());
                    for data in [ptr::null_mut(), match_data] {
                        let mut length = room.min(buffer.len());
                        let before = rust_requests();
                        bits8::substitute(
                            code,
                            subject.as_ptr(),
                            subject.len(),
                            0,
                            options,
                            data,
                            mcontext,
                            replacement.as_ptr(),
                            replacement.len(),
                            buffer.as_mut_ptr(),
                            &mut length,
                        );
                        let requests = rust_requests() - before;
                        assert_eq!(requests, 0, "{line}");
                        runs += 1;
                    }
                    bits8::match_data_free(match_data);
                }
                _ => {}
            }
        }
    }
    assert!(runs > 20000);
    // SAFETY: the blocks are live.
    unsafe {
        bits8::code_free(code);
        bits8::compile_context_free(ccontext);
        bits8::match_context_free(mcontext);
    }
}

/// The getters of contexts give the defaults of the build, the values of
/// the setters and the values of a copy, and refuse null pointers, in each
/// width, pcre2_context.c, pcre2_get_bsr() and the ones after it.
#[test]
fn contexts_give_back_their_settings_in_each_width() {
    use pcre2_oxide::raw::config::{
        BSR_DEFAULT, HEAP_LIMIT, MATCH_LIMIT, MATCH_LIMIT_DEPTH, NEWLINE_DEFAULT, PARENS_NEST_LIMIT,
    };
    macro_rules! check {
        ($bits:ident) => {{
            // SAFETY: the contexts and the values live through the calls.
            unsafe {
                let ccontext = $bits::compile_context_create(ptr::null());
                let compile_settings = |ccontext| {
                    let (mut bsr, mut length, mut newline, mut nest) = (0, 0, 0, 0);
                    assert_eq!($bits::get_bsr(ccontext, &mut bsr), 0);
                    assert_eq!($bits::get_max_pattern_length(ccontext, &mut length), 0);
                    assert_eq!($bits::get_newline(ccontext, &mut newline), 0);
                    assert_eq!($bits::get_parens_nest_limit(ccontext, &mut nest), 0);
                    (bsr, length, newline, nest)
                };
                assert_eq!(
                    compile_settings(ccontext),
                    (BSR_DEFAULT, PCRE2_UNSET, NEWLINE_DEFAULT, PARENS_NEST_LIMIT)
                );
                assert_eq!($bits::set_bsr(ccontext, PCRE2_BSR_ANYCRLF), 0);
                assert_eq!($bits::set_max_pattern_length(ccontext, 77), 0);
                assert_eq!($bits::set_newline(ccontext, PCRE2_NEWLINE_CRLF), 0);
                assert_eq!($bits::set_newline(ccontext, 99), PCRE2_ERROR_BADDATA);
                assert_eq!($bits::set_parens_nest_limit(ccontext, 9), 0);
                let copy = $bits::compile_context_copy(ccontext);
                let set = (PCRE2_BSR_ANYCRLF, 77, PCRE2_NEWLINE_CRLF, 9);
                assert_eq!(compile_settings(ccontext), set);
                assert_eq!(compile_settings(copy), set);

                let mcontext = $bits::match_context_create(ptr::null());
                let match_settings = |mcontext| {
                    let (mut offset, mut depth, mut heap, mut matches) = (0, 0, 0, 0);
                    assert_eq!($bits::get_offset_limit(mcontext, &mut offset), 0);
                    assert_eq!($bits::get_depth_limit(mcontext, &mut depth), 0);
                    assert_eq!($bits::get_heap_limit(mcontext, &mut heap), 0);
                    assert_eq!($bits::get_match_limit(mcontext, &mut matches), 0);
                    (offset, depth, heap, matches)
                };
                assert_eq!(
                    match_settings(mcontext),
                    (PCRE2_UNSET, MATCH_LIMIT_DEPTH, HEAP_LIMIT, MATCH_LIMIT)
                );
                assert_eq!($bits::set_offset_limit(mcontext, 999), 0);
                assert_eq!($bits::set_depth_limit(mcontext, 5), 0);
                assert_eq!($bits::set_heap_limit(mcontext, 6), 0);
                assert_eq!($bits::set_match_limit(mcontext, 7), 0);
                assert_eq!(match_settings(mcontext), (999, 5, 6, 7));

                let (mut value, mut size) = (0u32, 0usize);
                assert_eq!($bits::get_bsr(ptr::null(), &mut value), PCRE2_ERROR_NULL);
                assert_eq!(
                    $bits::get_newline(ccontext, ptr::null_mut()),
                    PCRE2_ERROR_NULL
                );
                assert_eq!(
                    $bits::get_max_pattern_length(ptr::null(), &mut size),
                    PCRE2_ERROR_NULL
                );
                assert_eq!(
                    $bits::get_heap_limit(ptr::null(), &mut value),
                    PCRE2_ERROR_NULL
                );
                assert_eq!(
                    $bits::get_offset_limit(mcontext, ptr::null_mut()),
                    PCRE2_ERROR_NULL
                );
                $bits::compile_context_free(ccontext);
                $bits::compile_context_free(copy);
                $bits::match_context_free(mcontext);
            }
        }};
    }
    check!(bits8);
    check!(bits16);
    check!(bits32);
}

/// `pcre2_get_subject()` gives the subject of the caller, the copy of it
/// with a zero after it, or null for a subject that was null, also after a
/// substitution, `pcre2_match()`.
#[test]
fn match_data_gives_back_the_subject_of_the_last_match() {
    let (mut error, mut offset) = (0, 0);
    let pattern: Vec<u16> = "a*".encode_utf16().collect();
    // SAFETY: the pattern, the subjects and the blocks live through the
    // test, and the subject of the block is read while it is alive.
    unsafe {
        let code = bits16::compile(
            pattern.as_ptr(),
            pattern.len(),
            0,
            &mut error,
            &mut offset,
            ptr::null(),
        );
        let data = bits16::match_data_create_from_pattern(code, ptr::null());
        let subject: Vec<u16> = "aab".encode_utf16().collect();
        let mut length = 0;

        assert_eq!(
            bits16::match_(code, subject.as_ptr(), 3, 1, 0, data, ptr::null()),
            1
        );
        assert_eq!(bits16::get_subject(data, &mut length), subject.as_ptr());
        assert_eq!(length, 3);
        assert_eq!(bits16::get_subject(data, ptr::null_mut()), subject.as_ptr());

        let copy = PCRE2_COPY_MATCHED_SUBJECT;
        assert_eq!(
            bits16::match_(code, subject.as_ptr(), 3, 0, copy, data, ptr::null()),
            1
        );
        let kept = bits16::get_subject(data, &mut length);
        assert_ne!(kept, subject.as_ptr());
        assert_eq!(std::slice::from_raw_parts(kept, 4), [97, 97, 98, 0]);
        assert_eq!(length, 3);

        // An empty copy is a block with the zero alone.
        assert_eq!(
            bits16::match_(code, subject.as_ptr(), 0, 0, copy, data, ptr::null()),
            1
        );
        let kept = bits16::get_subject(data, &mut length);
        assert_eq!((kept.is_null(), *kept, length), (false, 0, 0));

        assert_eq!(
            bits16::match_(code, ptr::null(), 0, 0, 0, data, ptr::null()),
            1
        );
        assert_eq!(bits16::get_subject(data, &mut length), ptr::null());
        assert_eq!(length, 0);
        // The null subject is the subject of that match for a substitution.
        let mut buffer = [0u16; 4];
        let mut size = buffer.len();
        let matched = PCRE2_SUBSTITUTE_MATCHED;
        let rc = bits16::substitute(
            code,
            ptr::null(),
            0,
            0,
            matched,
            data,
            ptr::null(),
            [120u16].as_ptr(),
            1,
            buffer.as_mut_ptr(),
            &mut size,
        );
        assert_eq!((rc, size, buffer[0]), (1, 1, 120));

        assert_eq!(
            bits16::match_(code, subject.as_ptr(), 3, 0, 0, data, ptr::null()),
            1
        );
        let mut size = buffer.len();
        let rc = bits16::substitute(
            code,
            ptr::null(),
            0,
            0,
            0,
            data,
            ptr::null(),
            [120u16].as_ptr(),
            1,
            buffer.as_mut_ptr(),
            &mut size,
        );
        assert_eq!(rc, 1);
        assert_eq!(bits16::get_subject(data, &mut length), ptr::null());

        let mut workspace = [0; 100];
        let mut dfa = |subject: *const u16, length| {
            bits16::dfa_match(
                code,
                subject,
                length,
                0,
                0,
                data,
                ptr::null(),
                workspace.as_mut_ptr(),
                workspace.len(),
            )
        };
        assert_eq!(dfa(subject.as_ptr(), 3), 1);
        assert_eq!(bits16::get_subject(data, &mut length), subject.as_ptr());
        assert_eq!(dfa(ptr::null(), 0), 1);
        assert_eq!(bits16::get_subject(data, &mut length), ptr::null());

        assert_eq!(bits16::get_subject(ptr::null(), &mut length), ptr::null());
        bits16::match_data_free(data);
        bits16::code_free(code);
    }
}
