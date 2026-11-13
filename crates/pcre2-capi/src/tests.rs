//! Calls of the exported functions as a C program makes them.

use std::ffi::c_int;
use std::ptr;

use pcre2_rs::*;

use crate::exports::{bits16, bits8};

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
