//! Calls of the exported functions as a C program makes them.

use std::ffi::c_int;
use std::ptr;

use pcre2_rs::*;

use crate::exports::{bits16, bits32, bits8};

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
            8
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
    assert!(text.starts_with("10.49 "));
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
