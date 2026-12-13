//! The unit tests of `pcre2test -unittest`, after `unittest()` of
//! pcre2test_inc.h. They call the C interface for one width with error and
//! edge cases that the test files do not reach, and stop at the first check
//! that fails, whose name they return. The tests of JIT are left out, as in
//! a build of the original without it.

use std::alloc::{alloc, dealloc, Layout};
use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};

use pcre2_oxide::raw::config::{
    BSR_DEFAULT, HEAP_LIMIT, LINK_SIZE, MATCH_LIMIT, MATCH_LIMIT_DEPTH, NEWLINE_DEFAULT,
    PARENS_NEST_LIMIT,
};
use pcre2_oxide::raw::internal::COMPILE_ERROR_BASE;
use pcre2_oxide::raw::posix::{REG_ASSERT, REG_INVARG, REG_NOMATCH, REG_STARTEND};
use pcre2_oxide::raw::*;

use crate::compile::CalloutEnumerateBlock;
use crate::posix::RegexT;

/// `mallocs_until_failure` of pcre2test. `i32::MAX` lets every request
/// through, otherwise the count of requests that still get memory.
static MALLOCS_UNTIL_FAILURE: AtomicI32 = AtomicI32::new(i32::MAX);

fn set_mallocs_until_failure(count: i32) {
    MALLOCS_UNTIL_FAILURE.store(count, Ordering::SeqCst);
}

/// The room in front of a block of `my_malloc` for its size. It keeps the
/// block aligned as the C library does.
const SIZE_ROOM: usize = 16;

/// `my_malloc()` of pcre2test, which fails when the count runs out.
unsafe extern "C" fn my_malloc(size: usize, _data: *mut c_void) -> *mut c_void {
    let left = MALLOCS_UNTIL_FAILURE.load(Ordering::SeqCst);
    if left != i32::MAX {
        MALLOCS_UNTIL_FAILURE.store(left - 1, Ordering::SeqCst);
        if left <= 0 {
            return ptr::null_mut();
        }
    }
    let Some(layout) = size
        .checked_add(SIZE_ROOM)
        .and_then(|total| Layout::from_size_align(total, SIZE_ROOM).ok())
    else {
        return ptr::null_mut();
    };
    // SAFETY: the layout has a size above zero. The size goes in front of
    // the block for `my_free`.
    unsafe {
        let base = alloc(layout);
        if base.is_null() {
            return ptr::null_mut();
        }
        base.cast::<usize>().write(size);
        base.add(SIZE_ROOM).cast()
    }
}

/// `my_free()` of pcre2test.
unsafe extern "C" fn my_free(block: *mut c_void, _data: *mut c_void) {
    if block.is_null() {
        return;
    }
    // SAFETY: the block comes from `my_malloc`, with its size in front.
    unsafe {
        let base = block.cast::<u8>().sub(SIZE_ROOM);
        let size = base.cast::<usize>().read();
        dealloc(
            base,
            Layout::from_size_align_unchecked(size + SIZE_ROOM, SIZE_ROOM),
        );
    }
}

/// `callout_enumerate_function_void()` of pcre2test.
unsafe extern "C" fn enumerate_void<U>(
    _block: *mut CalloutEnumerateBlock<U>,
    _data: *mut c_void,
) -> c_int {
    0
}

/// `callout_enumerate_function_fail()` of pcre2test, which returns the
/// number that its data points to.
unsafe extern "C" fn enumerate_fail<U>(
    _block: *mut CalloutEnumerateBlock<U>,
    data: *mut c_void,
) -> c_int {
    // SAFETY: the tests pass the address of an int.
    unsafe { *data.cast::<c_int>() }
}

/// A string of ASCII in code units with a zero at its end.
fn units<U: CodeUnit>(text: &[u8]) -> Vec<U> {
    text.iter()
        .chain(&[0])
        .map(|&c| U::from_u32(u32::from(c)))
        .collect()
}

/// The units of a zero-terminated string up to its zero, as `pcre2_strcmp_c8`
/// compares them.
fn equals<U: CodeUnit>(buffer: &[U], text: &str) -> bool {
    let end = buffer
        .iter()
        .position(|u| u.to_u32() == 0)
        .unwrap_or(buffer.len());
    buffer[..end]
        .iter()
        .map(|u| u.to_u32())
        .eq(text.bytes().map(u32::from))
}

/// The size of the header of serialized data with the character tables,
/// and the offsets of the size and the magic number of a code block.
const SERIALIZED_HEADER: usize = 16;
const TABLES_LENGTH: usize = 1088;
const SERIALIZED_TABLES_END: usize = SERIALIZED_HEADER + TABLES_LENGTH;
/// The offset of the number of patterns in that header.
const NUMBER_OF_CODES_OFFSET: usize = 12;
const BLOCKSIZE_OFFSET: usize = 72;
const MAGIC_OFFSET: usize = 88;

/// Sets `N` bytes of serialized data at `at` to zero and gives the bytes
/// that were there. The data is changed through its pointer alone, which
/// the decoder reads in between.
///
/// # Safety
/// `at + N` must lie inside the data at `bytes`.
unsafe fn clear<const N: usize>(bytes: *mut u8, at: usize) -> [u8; N] {
    let mut saved = [0u8; N];
    unsafe {
        ptr::copy_nonoverlapping(bytes.add(at), saved.as_mut_ptr(), N);
        ptr::write_bytes(bytes.add(at), 0, N);
    }
    saved
}

/// Puts back the bytes that `clear()` gave.
///
/// # Safety
/// As for `clear()`.
unsafe fn restore<const N: usize>(bytes: *mut u8, at: usize, saved: [u8; N]) {
    unsafe { ptr::copy_nonoverlapping(saved.as_ptr(), bytes.add(at), N) };
}

/// Runs the unit tests for the width of `width` bits. The error names the
/// check that failed, as the original prints it.
pub fn unittest(width: u32) -> Result<(), &'static str> {
    let result = match width {
        16 => bits16::run(),
        32 => bits32::run(),
        _ => bits8::run(),
    };
    set_mallocs_until_failure(i32::MAX);
    result
}

/// Fails the test with its name when the condition is false.
macro_rules! check {
    ($condition:expr, $name:expr) => {
        if !$condition {
            return Err($name);
        }
    };
}

/// Fails the test with the name of the getter unless it gives the value.
macro_rules! check_get {
    ($get:path, $context:expr, $expected:expr, $name:expr) => {{
        let expected = $expected;
        let mut value = expected ^ 123;
        let rc = $get($context, &raw mut value);
        check!(rc == 0 && value == expected, $name);
    }};
}

/// The tests of one width. `$api` is the module of its functions, `$other`
/// the one of another width for the checks of a mismatched mode.
macro_rules! unittest_width {
    ($api:ident, $U:ty, $other:ident, $O:ty, $posix:expr) => {
        pub mod $api {
            use super::*;
            use crate::compile::CodeBlock;
            use crate::context::{CompileContext, ConvertContext, GeneralContext, MatchContext};
            use crate::exports::$api as api;
            use crate::exports::$other as other;
            use crate::match_data::MatchDataBlock;

            type U = $U;

            /// Everything that the tests create, freed at the end whether
            /// they pass or fail, as at `EXIT` in the original.
            struct State {
                gen: *mut GeneralContext,
                gen_copy: *mut GeneralContext,
                pat: *mut CompileContext,
                pat_copy: *mut CompileContext,
                dat: *mut MatchContext<U>,
                dat_copy: *mut MatchContext<U>,
                con: *mut ConvertContext,
                con_copy: *mut ConvertContext,
                match_data: *mut MatchDataBlock<U>,
                code: *mut CodeBlock<U>,
                other_code: *mut CodeBlock<$O>,
                subs_other_code: *mut CodeBlock<U>,
                preg: RegexT,
                /// Zeros where a compiled pattern should be.
                invalid_code: Vec<u64>,
            }

            pub fn run() -> Result<(), &'static str> {
                let mut state = State {
                    gen: ptr::null_mut(),
                    gen_copy: ptr::null_mut(),
                    pat: ptr::null_mut(),
                    pat_copy: ptr::null_mut(),
                    dat: ptr::null_mut(),
                    dat_copy: ptr::null_mut(),
                    con: ptr::null_mut(),
                    con_copy: ptr::null_mut(),
                    match_data: ptr::null_mut(),
                    code: ptr::null_mut(),
                    other_code: ptr::null_mut(),
                    subs_other_code: ptr::null_mut(),
                    preg: RegexT {
                        re_pcre2_code: ptr::null_mut(),
                        re_match_data: ptr::null_mut(),
                        re_endp: ptr::null(),
                        re_nsub: 0,
                        re_erroffset: 0,
                        re_cflags: 0,
                    },
                    invalid_code: vec![0; 128],
                };
                // SAFETY: the tests pass the functions valid pointers or
                // null where the interface allows it, as the original does.
                let result = unsafe { tests(&mut state) };
                set_mallocs_until_failure(i32::MAX);
                // SAFETY: each pointer is null or a block of the library
                // that nothing else frees.
                unsafe {
                    if $posix {
                        crate::exports::posix::regfree(&raw mut state.preg);
                    }
                    api::code_free(state.code);
                    other::code_free(state.other_code);
                    api::code_free(state.subs_other_code);
                    api::match_data_free(state.match_data);
                    api::convert_context_free(state.con_copy);
                    api::match_context_free(state.dat_copy);
                    api::compile_context_free(state.pat_copy);
                    api::general_context_free(state.gen_copy);
                    api::convert_context_free(state.con);
                    api::match_context_free(state.dat);
                    api::compile_context_free(state.pat);
                    api::general_context_free(state.gen);
                }
                result
            }

            unsafe fn tests(s: &mut State) -> Result<(), &'static str> {
                unsafe {
                    config()?;
                    contexts(s)?;
                    context_values(s)?;
                    compile_and_match_data(s)?;
                    info_and_posix(s)?;
                    error_messages()?;
                    tables_and_callouts(s)?;
                    substrings(s)?;
                    substrings_after_early_failure(s)?;
                    substitute_matched(s)?;
                    serialize_decode_cleanup()
                }
            }

            unsafe fn config() -> Result<(), &'static str> {
                let null = ptr::null_mut();
                for what in [
                    PCRE2_CONFIG_BSR,
                    PCRE2_CONFIG_COMPILED_WIDTHS,
                    PCRE2_CONFIG_DEPTHLIMIT,
                    PCRE2_CONFIG_EFFECTIVE_LINKSIZE,
                    PCRE2_CONFIG_HEAPLIMIT,
                    PCRE2_CONFIG_JIT,
                    PCRE2_CONFIG_LINKSIZE,
                    PCRE2_CONFIG_MATCHLIMIT,
                    PCRE2_CONFIG_NEVER_BACKSLASH_C,
                    PCRE2_CONFIG_NEWLINE,
                    PCRE2_CONFIG_PARENSLIMIT,
                    PCRE2_CONFIG_STACKRECURSE,
                    PCRE2_CONFIG_TABLES_LENGTH,
                    PCRE2_CONFIG_UNICODE,
                ] {
                    let rc = unsafe { api::config(what, null) };
                    check!(rc == 4, "pcre2_config(NULL)");
                }
                let letter = U::from_u32(u32::from(b'a'));
                let mut buffer = [letter; 256];
                let rc = unsafe { api::config(PCRE2_CONFIG_JITTARGET, null) };
                let rc_buffer =
                    unsafe { api::config(PCRE2_CONFIG_JITTARGET, buffer.as_mut_ptr().cast()) };
                check!(
                    rc == PCRE2_ERROR_BADOPTION
                        && rc_buffer == PCRE2_ERROR_BADOPTION
                        && buffer[0] == letter,
                    "pcre2_config(disabled JIT target)"
                );
                for what in [PCRE2_CONFIG_UNICODE_VERSION, PCRE2_CONFIG_VERSION] {
                    let length = unsafe { api::config(what, null) };
                    check!(length > 1 && length < 256, "pcre2_config(string size)");
                    let end = length as usize;
                    buffer.fill(letter);
                    let rc = unsafe { api::config(what, buffer.as_mut_ptr().cast()) };
                    check!(
                        rc == length
                            && buffer.iter().position(|&u| u == 0) == Some(end - 1)
                            && buffer[end] == letter,
                        "pcre2_config(string contents and terminator)"
                    );
                }

                for (what, expected) in [
                    (PCRE2_CONFIG_BSR, BSR_DEFAULT),
                    (PCRE2_CONFIG_DEPTHLIMIT, MATCH_LIMIT_DEPTH),
                    (PCRE2_CONFIG_RECURSIONLIMIT, MATCH_LIMIT_DEPTH),
                    (PCRE2_CONFIG_HEAPLIMIT, HEAP_LIMIT),
                    (PCRE2_CONFIG_MATCHLIMIT, MATCH_LIMIT),
                    (PCRE2_CONFIG_NEWLINE, NEWLINE_DEFAULT),
                    (PCRE2_CONFIG_PARENSLIMIT, PARENS_NEST_LIMIT),
                    (PCRE2_CONFIG_STACKRECURSE, 0),
                    (PCRE2_CONFIG_LINKSIZE, LINK_SIZE as u32),
                    (PCRE2_CONFIG_TABLES_LENGTH, TABLES_LENGTH as u32),
                ] {
                    let mut values = [123u32, 99, 456];
                    let rc = unsafe { api::config(what, values.as_mut_ptr().add(1).cast()) };
                    check!(
                        rc == 0 && values == [123, expected, 456],
                        "pcre2_config(numeric value)"
                    );
                }

                let mut uval = 123u32;
                let rc = unsafe { api::config(999, null) };
                check!(rc == PCRE2_ERROR_BADOPTION, "pcre2_config(bad option)");
                let rc = unsafe { api::config(999, (&raw mut uval).cast()) };
                check!(
                    rc == PCRE2_ERROR_BADOPTION && uval == 123,
                    "pcre2_config(bad option)"
                );
                Ok(())
            }

            unsafe fn contexts(s: &mut State) -> Result<(), &'static str> {
                unsafe {
                    s.gen = api::general_context_create(None, None, ptr::null_mut());
                    check!(!s.gen.is_null(), "pcre2_general_context_create(null)");
                    api::general_context_free(s.gen);

                    set_mallocs_until_failure(0);
                    s.gen = api::general_context_create(
                        Some(my_malloc),
                        Some(my_free),
                        ptr::null_mut(),
                    );
                    check!(s.gen.is_null(), "pcre2_general_context_create(malloc)");

                    set_mallocs_until_failure(1);
                    s.gen = api::general_context_create(
                        Some(my_malloc),
                        Some(my_free),
                        ptr::null_mut(),
                    );
                    check!(!s.gen.is_null(), "pcre2_general_context_create(malloc)");

                    s.pat = api::compile_context_create(s.gen);
                    check!(s.pat.is_null(), "pcre2_compile_context_create()");
                    s.dat = api::match_context_create(s.gen);
                    check!(s.dat.is_null(), "pcre2_match_context_create()");
                    s.con = api::convert_context_create(s.gen);
                    check!(s.con.is_null(), "pcre2_convert_context_create()");

                    s.pat = api::compile_context_create(ptr::null());
                    check!(!s.pat.is_null(), "pcre2_compile_context_create(null)");
                    api::compile_context_free(s.pat);
                    s.dat = api::match_context_create(ptr::null());
                    check!(!s.dat.is_null(), "pcre2_match_context_create(null)");
                    api::match_context_free(s.dat);
                    s.con = api::convert_context_create(ptr::null());
                    check!(!s.con.is_null(), "pcre2_convert_context_create(null)");
                    api::convert_context_free(s.con);

                    set_mallocs_until_failure(i32::MAX);
                    s.pat = api::compile_context_create(s.gen);
                    check!(!s.pat.is_null(), "pcre2_compile_context_create()");
                    s.dat = api::match_context_create(s.gen);
                    check!(!s.dat.is_null(), "pcre2_match_context_create()");
                    s.con = api::convert_context_create(s.gen);
                    check!(!s.con.is_null(), "pcre2_convert_context_create()");

                    set_mallocs_until_failure(0);
                    s.gen_copy = api::general_context_copy(s.gen);
                    check!(s.gen_copy.is_null(), "pcre2_general_context_copy()");
                    s.pat_copy = api::compile_context_copy(s.pat);
                    check!(s.pat_copy.is_null(), "pcre2_compile_context_copy()");
                    s.dat_copy = api::match_context_copy(s.dat);
                    check!(s.dat_copy.is_null(), "pcre2_match_context_copy()");
                    s.con_copy = api::convert_context_copy(s.con);
                    check!(s.con_copy.is_null(), "pcre2_convert_context_copy()");

                    set_mallocs_until_failure(i32::MAX);
                    s.gen_copy = api::general_context_copy(s.gen);
                    check!(!s.gen_copy.is_null(), "pcre2_general_context_copy()");
                    s.pat_copy = api::compile_context_copy(s.pat);
                    check!(!s.pat_copy.is_null(), "pcre2_compile_context_copy()");
                    s.dat_copy = api::match_context_copy(s.dat);
                    check!(!s.dat_copy.is_null(), "pcre2_match_context_copy()");
                    s.con_copy = api::convert_context_copy(s.con);
                    check!(!s.con_copy.is_null(), "pcre2_convert_context_copy()");

                    let copy = api::general_context_copy(ptr::null());
                    check!(copy.is_null(), "pcre2_general_context_copy(null)");
                    let copy = api::compile_context_copy(ptr::null());
                    check!(copy.is_null(), "pcre2_compile_context_copy(null)");
                    let copy: *mut MatchContext<U> = api::match_context_copy(ptr::null());
                    check!(copy.is_null(), "pcre2_match_context_copy(null)");
                    let copy = api::convert_context_copy(ptr::null());
                    check!(copy.is_null(), "pcre2_convert_context_copy(null)");
                }
                Ok(())
            }

            /// The defaults of the contexts, and each value set and read.
            unsafe fn context_values(s: &mut State) -> Result<(), &'static str> {
                let (pat, dat) = (s.pat, s.dat);
                unsafe {
                    check_get!(api::get_bsr, pat, BSR_DEFAULT, "pcre2_get_bsr()");
                    check_get!(
                        api::get_max_pattern_length,
                        pat,
                        PCRE2_UNSET,
                        "pcre2_get_max_pattern_length()"
                    );
                    check_get!(
                        api::get_newline,
                        pat,
                        NEWLINE_DEFAULT,
                        "pcre2_get_newline()"
                    );
                    check_get!(
                        api::get_parens_nest_limit,
                        pat,
                        PARENS_NEST_LIMIT,
                        "pcre2_get_parens_nest_limit()"
                    );
                    check_get!(
                        api::get_offset_limit,
                        dat,
                        PCRE2_UNSET,
                        "pcre2_get_offset_limit()"
                    );
                    check_get!(
                        api::get_depth_limit,
                        dat,
                        MATCH_LIMIT_DEPTH,
                        "pcre2_get_depth_limit()"
                    );
                    check_get!(
                        api::get_heap_limit,
                        dat,
                        HEAP_LIMIT,
                        "pcre2_get_heap_limit()"
                    );
                    check_get!(
                        api::get_match_limit,
                        dat,
                        MATCH_LIMIT,
                        "pcre2_get_match_limit()"
                    );

                    let rc = api::set_compile_extra_options(s.pat, 0);
                    check!(rc == 0, "pcre2_set_compile_extra_options()");
                    let rc = api::set_max_pattern_length(s.pat, 10);
                    check!(rc == 0, "pcre2_set_max_pattern_length()");
                    let rc = api::set_max_pattern_compiled_length(s.pat, 256);
                    check!(rc == 0, "pcre2_set_max_pattern_compiled_length()");
                    let rc = api::set_max_varlookbehind(s.pat, 0);
                    check!(rc == 0, "pcre2_set_max_varlookbehind()");

                    for value in [999, 0, PCRE2_UNSET] {
                        let rc = api::set_offset_limit(dat, value);
                        check!(rc == 0, "pcre2_set_offset_limit()");
                        check_get!(
                            api::get_offset_limit,
                            dat,
                            value,
                            "pcre2_get_offset_limit()"
                        );
                    }

                    let rc = api::set_bsr(pat, 999);
                    check!(rc == PCRE2_ERROR_BADDATA, "pcre2_set_bsr()");
                    for value in [PCRE2_BSR_UNICODE, PCRE2_BSR_ANYCRLF] {
                        let rc = api::set_bsr(pat, value);
                        check!(rc == 0, "pcre2_set_bsr()");
                        check_get!(api::get_bsr, pat, value, "pcre2_get_bsr()");
                    }

                    let rc = api::set_newline(pat, 999);
                    check!(rc == PCRE2_ERROR_BADDATA, "pcre2_set_newline()");
                    for value in [PCRE2_NEWLINE_CR, PCRE2_NEWLINE_ANYCRLF] {
                        let rc = api::set_newline(pat, value);
                        check!(rc == 0, "pcre2_set_newline()");
                        check_get!(api::get_newline, pat, value, "pcre2_get_newline()");
                    }
                    for value in [100, 250] {
                        let rc = api::set_parens_nest_limit(pat, value);
                        check!(rc == 0, "pcre2_set_parens_nest_limit()");
                        check_get!(
                            api::get_parens_nest_limit,
                            pat,
                            value,
                            "pcre2_get_parens_nest_limit()"
                        );
                    }
                    for value in [12345, PCRE2_UNSET] {
                        let rc = api::set_max_pattern_length(pat, value);
                        check!(rc == 0, "pcre2_set_max_pattern_length()");
                        check_get!(
                            api::get_max_pattern_length,
                            pat,
                            value,
                            "pcre2_get_max_pattern_length()"
                        );
                    }
                    for value in [123_456, MATCH_LIMIT] {
                        let rc = api::set_depth_limit(dat, value);
                        check!(rc == 0, "pcre2_set_depth_limit()");
                        check_get!(api::get_depth_limit, dat, value, "pcre2_get_depth_limit()");
                    }
                    for value in [123_456, HEAP_LIMIT] {
                        let rc = api::set_heap_limit(dat, value);
                        check!(rc == 0, "pcre2_set_heap_limit()");
                        check_get!(api::get_heap_limit, dat, value, "pcre2_get_heap_limit()");
                    }
                    for value in [123_456, MATCH_LIMIT] {
                        let rc = api::set_match_limit(dat, value);
                        check!(rc == 0, "pcre2_set_match_limit()");
                        check_get!(api::get_match_limit, dat, value, "pcre2_get_match_limit()");
                    }

                    let rc = api::set_recursion_limit(s.dat, 10);
                    check!(rc == 0, "pcre2_set_recursion_limit()");
                    let rc =
                        api::set_recursion_memory_management(s.dat, None, None, ptr::null_mut());
                    check!(rc == 0, "pcre2_set_recursion_memory_management()");
                    let rc = api::set_optimize(s.pat, PCRE2_AUTO_POSSESS - 1);
                    check!(
                        rc == PCRE2_ERROR_BADOPTION,
                        "pcre2_set_optimize(bad option)"
                    );
                    let rc = api::set_optimize(s.pat, PCRE2_START_OPTIMIZE_OFF + 1);
                    check!(
                        rc == PCRE2_ERROR_BADOPTION,
                        "pcre2_set_optimize(bad option)"
                    );
                    let rc = api::set_glob_escape(s.con, 0);
                    check!(rc == 0, "pcre2_set_glob_escape(0)");
                    let rc = api::set_glob_escape(s.con, 1);
                    check!(rc == PCRE2_ERROR_BADDATA, "pcre2_set_glob_escape(1)");
                    let rc = api::set_glob_escape(s.con, 256);
                    check!(rc == PCRE2_ERROR_BADDATA, "pcre2_set_glob_escape(256)");
                }
                Ok(())
            }

            unsafe fn compile_and_match_data(s: &mut State) -> Result<(), &'static str> {
                let pattern = units::<U>(b"abc");
                let mut errorcode: c_int = 0;
                let mut erroroffset: usize = 0;
                unsafe {
                    s.code = api::compile(
                        pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        ptr::null_mut(),
                        &raw mut erroroffset,
                        s.pat,
                    );
                    check!(s.code.is_null(), "test pattern compilation");
                    s.code = api::compile(
                        pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        &raw mut errorcode,
                        ptr::null_mut(),
                        s.pat,
                    );
                    check!(
                        s.code.is_null() && errorcode == PCRE2_ERROR_NULL_ERROROFFSET,
                        "test pattern compilation"
                    );
                    s.code = api::compile(
                        pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        &raw mut errorcode,
                        &raw mut erroroffset,
                        s.pat,
                    );
                    check!(
                        !s.code.is_null() && errorcode == 100 && erroroffset == 0,
                        "test pattern compilation"
                    );

                    let other_pattern = units::<$O>(b"abc");
                    s.other_code = other::compile(
                        other_pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        &raw mut errorcode,
                        &raw mut erroroffset,
                        ptr::null(),
                    );
                    check!(!s.other_code.is_null(), "bitmode mismatch compile");

                    set_mallocs_until_failure(0);
                    s.match_data = api::match_data_create(10, s.gen);
                    check!(s.match_data.is_null(), "pcre2_match_data_create()");
                    s.match_data = api::match_data_create(10, ptr::null());
                    check!(!s.match_data.is_null(), "pcre2_match_data_create()");
                    check!(
                        api::get_ovector_count(s.match_data) == 10,
                        "pcre2_get_ovector_count()"
                    );
                    check!(
                        api::get_match_data_size(s.match_data)
                            == size_of::<MatchDataBlock<U>>() + 20 * size_of::<usize>(),
                        "pcre2_get_match_data_size()"
                    );

                    set_mallocs_until_failure(i32::MAX);
                    api::match_data_free(s.match_data);
                    s.match_data = api::match_data_create(0, s.gen);
                    check!(!s.match_data.is_null(), "pcre2_match_data_create()");
                    check!(
                        api::get_ovector_count(s.match_data) == 1,
                        "pcre2_get_ovector_count()"
                    );
                    check!(
                        api::get_match_data_size(s.match_data)
                            == size_of::<MatchDataBlock<U>>() + 2 * size_of::<usize>(),
                        "pcre2_get_match_data_size(minimum)"
                    );

                    api::match_data_free(s.match_data);
                    s.match_data = api::match_data_create_from_pattern(ptr::null(), ptr::null());
                    check!(
                        s.match_data.is_null(),
                        "pcre2_match_data_create_from_pattern(null)"
                    );
                    s.match_data = api::match_data_create_from_pattern(s.code, ptr::null());
                    check!(
                        !s.match_data.is_null(),
                        "pcre2_match_data_create_from_pattern()"
                    );
                    check!(
                        api::get_ovector_count(s.match_data) == 1,
                        "pcre2_get_ovector_count()"
                    );

                    set_mallocs_until_failure(0);
                    api::match_data_free(s.match_data);
                    s.match_data = api::match_data_create_from_pattern(s.code, s.gen);
                    check!(
                        s.match_data.is_null(),
                        "pcre2_match_data_create_from_pattern()"
                    );

                    set_mallocs_until_failure(i32::MAX);
                    api::match_data_free(s.match_data);
                    s.match_data = api::match_data_create_from_pattern(s.code, s.gen);
                    check!(
                        !s.match_data.is_null(),
                        "pcre2_match_data_create_from_pattern()"
                    );

                    for options in [0, PCRE2_COPY_MATCHED_SUBJECT] {
                        let rc = api::match_(
                            s.code,
                            pattern.as_ptr(),
                            PCRE2_ZERO_TERMINATED,
                            0,
                            options,
                            s.match_data,
                            ptr::null(),
                        );
                        check!(rc == 1, "pcre2_match()");
                        let subject = api::get_subject(s.match_data, ptr::null_mut());
                        check!(
                            (subject == pattern.as_ptr()) == (options == 0),
                            "pcre2_get_subject()"
                        );
                        let mut length = 123;
                        let subject = api::get_subject(s.match_data, &raw mut length);
                        check!(
                            std::slice::from_raw_parts(subject, pattern.len()) == pattern,
                            "pcre2_get_subject()"
                        );
                        check!(length == 3, "pcre2_get_subject() length");
                    }
                    api::match_data_free(s.match_data);
                    s.match_data = ptr::null_mut();
                }
                Ok(())
            }

            unsafe fn info_and_posix(s: &mut State) -> Result<(), &'static str> {
                let mut uval = 0u32;
                let field: *mut c_void = (&raw mut uval).cast();
                let invalid = s.invalid_code.as_ptr().cast::<CodeBlock<U>>();
                unsafe {
                    let rc = api::pattern_info(ptr::null(), PCRE2_INFO_NEWLINE, field);
                    check!(rc == PCRE2_ERROR_NULL, "pcre2_pattern_info(null)");
                    let rc = api::pattern_info(ptr::null(), 999, ptr::null_mut());
                    check!(
                        rc == PCRE2_ERROR_BADOPTION,
                        "pcre2_pattern_info(bad option, null code)"
                    );
                    let rc = api::pattern_info(s.code, 999, ptr::null_mut());
                    check!(
                        rc == PCRE2_ERROR_BADOPTION,
                        "pcre2_pattern_info(bad option)"
                    );
                    let rc = api::pattern_info(s.code, 999, field);
                    check!(
                        rc == PCRE2_ERROR_BADOPTION,
                        "pcre2_pattern_info(bad option)"
                    );
                    let rc = api::pattern_info(invalid, PCRE2_INFO_NEWLINE, field);
                    check!(rc == PCRE2_ERROR_BADMAGIC, "pcre2_pattern_info(bad magic)");
                    let rc = api::pattern_info(s.other_code.cast(), PCRE2_INFO_NEWLINE, field);
                    check!(
                        rc == PCRE2_ERROR_BADMODE,
                        "pcre2_pattern_info(bitmode mismatch)"
                    );
                }
                if !$posix {
                    return Ok(());
                }
                use crate::exports::posix::{regcomp, regerror, regexec};
                let mut buffer = [0u8; 256];
                unsafe {
                    let rc = regcomp(&raw mut s.preg, c"abc".as_ptr(), 0);
                    check!(rc == 0, "pcre2_regcomp()");
                    let rc = regexec(&raw const s.preg, c"zabcz".as_ptr(), 0, ptr::null_mut(), 0);
                    check!(rc == 0, "pcre2_regexec(0)");
                    let rc = regexec(
                        &raw const s.preg,
                        c"zabcz".as_ptr(),
                        0,
                        ptr::null_mut(),
                        REG_STARTEND,
                    );
                    check!(rc == REG_INVARG, "pcre2_regexec(REG_STARTEND)");

                    for code in [REG_ASSERT, REG_NOMATCH] {
                        buffer.fill(0);
                        let rc =
                            regerror(code, ptr::null(), buffer.as_mut_ptr().cast(), buffer.len());
                        let length = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
                        check!(
                            rc > 0 && rc <= buffer.len() && rc == length + 1,
                            "regerror()"
                        );
                    }
                    for code in [REG_ASSERT - 1, REG_NOMATCH + 1] {
                        let rc =
                            regerror(code, ptr::null(), buffer.as_mut_ptr().cast(), buffer.len());
                        let text = b"unknown error code\0";
                        check!(
                            rc == text.len() && buffer.starts_with(text),
                            "regerror(bad error code)"
                        );
                    }
                }
                Ok(())
            }

            unsafe fn error_messages() -> Result<(), &'static str> {
                let mut buffer = [0 as U; 256];
                unsafe {
                    let rc = api::get_error_message(PCRE2_ERROR_BADDATA, ptr::null_mut(), 0);
                    check!(rc == PCRE2_ERROR_NOMEMORY, "pcre2_get_error_message(null)");
                    let rc = api::get_error_message(PCRE2_ERROR_BADDATA, buffer.as_mut_ptr(), 0);
                    check!(rc == PCRE2_ERROR_NOMEMORY, "pcre2_get_error_message(null)");
                    let rc = api::get_error_message(PCRE2_ERROR_BADDATA, buffer.as_mut_ptr(), 4);
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY && equals(&buffer, "bad"),
                        "pcre2_get_error_message(null)"
                    );
                    let rc = api::get_error_message(PCRE2_ERROR_BADDATA, buffer.as_mut_ptr(), 14);
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY && equals(&buffer, "bad data valu"),
                        "pcre2_get_error_message(null)"
                    );
                    let rc = api::get_error_message(PCRE2_ERROR_BADDATA, buffer.as_mut_ptr(), 15);
                    check!(
                        rc == 14 && equals(&buffer, "bad data value"),
                        "pcre2_get_error_message(null)"
                    );

                    let a = U::from_u32(u32::from(b'a'));
                    let b = U::from_u32(u32::from(b'b'));
                    let rc = api::get_error_message(0, ptr::null_mut(), 0);
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY,
                        "pcre2_get_error_message(0, null)"
                    );
                    buffer[..2].copy_from_slice(&[a, b]);
                    let rc = api::get_error_message(0, buffer.as_mut_ptr(), 0);
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY && buffer[..2] == [a, b],
                        "pcre2_get_error_message(0, zero code units)"
                    );
                    let rc = api::get_error_message(0, buffer.as_mut_ptr(), 1);
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY && buffer[..2] == [0, b],
                        "pcre2_get_error_message(0, one code unit)"
                    );
                    let rc = api::get_error_message(0, buffer.as_mut_ptr(), 8);
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY && equals(&buffer, "no erro"),
                        "pcre2_get_error_message(0, truncated)"
                    );

                    let last_compile_error = PCRE2_ERROR_NULL_ERROROFFSET;
                    let last_match_error = PCRE2_ERROR_FRESHMATCHDATA;
                    for (code, size, text, name) in [
                        (0, 9, "no error", "pcre2_get_error_message(0)"),
                        (
                            COMPILE_ERROR_BASE,
                            9,
                            "no error",
                            "pcre2_get_error_message(COMPILE_ERROR_BASE)",
                        ),
                        (
                            last_compile_error,
                            256,
                            "erroroffset passed as NULL",
                            "pcre2_get_error_message(last compile error)",
                        ),
                        (
                            PCRE2_ERROR_PARTIALSUBS,
                            256,
                            "replacement $' or $_ not supported with partial match",
                            "pcre2_get_error_message(partial substitution)",
                        ),
                        (
                            last_match_error,
                            256,
                            "match data object has not been used by any match function",
                            "pcre2_get_error_message(last match error)",
                        ),
                    ] {
                        let rc = api::get_error_message(code, buffer.as_mut_ptr(), size);
                        check!(rc == text.len() as c_int && equals(&buffer, text), name);
                    }

                    for code in [
                        c_int::MIN,
                        c_int::MIN + 1,
                        c_int::MAX,
                        1,
                        COMPILE_ERROR_BASE - 1,
                        last_compile_error + 1,
                        last_match_error - 1,
                    ] {
                        let rc = api::get_error_message(code, ptr::null_mut(), 0);
                        check!(
                            rc == PCRE2_ERROR_BADDATA,
                            "pcre2_get_error_message(invalid code, null)"
                        );
                        for size in [0, 9] {
                            buffer[..2].copy_from_slice(&[a, b]);
                            let rc = api::get_error_message(code, buffer.as_mut_ptr(), size);
                            check!(
                                rc == PCRE2_ERROR_BADDATA && buffer[..2] == [a, b],
                                "pcre2_get_error_message(invalid code)"
                            );
                        }
                    }
                }
                Ok(())
            }

            unsafe fn tables_and_callouts(s: &mut State) -> Result<(), &'static str> {
                let invalid = s.invalid_code.as_ptr().cast::<CodeBlock<U>>();
                let mut errorcode: c_int = 0;
                let mut erroroffset: usize = 0;
                unsafe {
                    let tables = api::maketables(ptr::null());
                    check!(!tables.is_null(), "pcre2_maketables(null)");
                    api::maketables_free(ptr::null(), tables);
                    let tables = api::maketables(s.gen);
                    check!(!tables.is_null(), "pcre2_maketables()");
                    api::maketables_free(s.gen, tables);
                    api::maketables_free(s.gen, ptr::null());
                    api::maketables_free(ptr::null(), ptr::null());
                    set_mallocs_until_failure(0);
                    let tables = api::maketables(s.gen);
                    check!(tables.is_null(), "pcre2_maketables()");
                    set_mallocs_until_failure(i32::MAX);

                    let void = Some(enumerate_void::<U> as crate::compile::EnumerateFn<U>);
                    let fail = Some(enumerate_fail::<U> as crate::compile::EnumerateFn<U>);
                    let rc = api::callout_enumerate(ptr::null(), void, ptr::null_mut());
                    check!(rc == PCRE2_ERROR_NULL, "pcre2_callout_enumerate(null)");
                    let rc = api::callout_enumerate(invalid, None, ptr::null_mut());
                    check!(
                        rc == PCRE2_ERROR_NULL,
                        "pcre2_callout_enumerate(null callback)"
                    );
                    let rc = api::callout_enumerate(invalid, void, ptr::null_mut());
                    check!(
                        rc == PCRE2_ERROR_BADMAGIC,
                        "pcre2_callout_enumerate(invalid)"
                    );
                    let rc = api::callout_enumerate(s.other_code.cast(), void, ptr::null_mut());
                    check!(
                        rc == PCRE2_ERROR_BADMODE,
                        "pcre2_callout_enumerate(bitmode mismatch)"
                    );

                    for (pattern, number) in [(&b"(?C)"[..], -12), (&b"(?C\"Z\")"[..], -123)] {
                        api::code_free(s.code);
                        let pattern = units::<U>(pattern);
                        s.code = api::compile(
                            pattern.as_ptr(),
                            PCRE2_ZERO_TERMINATED,
                            0,
                            &raw mut errorcode,
                            &raw mut erroroffset,
                            ptr::null(),
                        );
                        check!(!s.code.is_null(), "test pattern compilation");
                        if number == -12 {
                            let rc = api::callout_enumerate(s.code, None, ptr::null_mut());
                            check!(
                                rc == PCRE2_ERROR_NULL,
                                "pcre2_callout_enumerate(null callback, valid code)"
                            );
                            let rc =
                                api::callout_enumerate(s.code, void, (&raw mut errorcode).cast());
                            check!(rc == 0, "pcre2_callout_enumerate(void)");
                        }
                        errorcode = number;
                        let rc = api::callout_enumerate(s.code, fail, (&raw mut errorcode).cast());
                        check!(rc == number, "pcre2_callout_enumerate(fail)");
                    }
                }
                Ok(())
            }

            unsafe fn substrings(s: &mut State) -> Result<(), &'static str> {
                let capture_pattern = units::<U>(b"a(?<N>.*)Z");
                let subject = units::<U>(b"abcZ");
                let name = units::<U>(b"N");
                let mut copy_buffer = [0 as U; 64];
                let mut sizeval: usize;
                let mut string: *mut U;
                let mut errorcode: c_int = 0;
                let mut erroroffset: usize = 0;
                unsafe {
                    api::substring_free(ptr::null_mut());
                    api::substring_list_free(ptr::null_mut());

                    api::code_free(s.code);
                    s.code = api::compile(
                        capture_pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        &raw mut errorcode,
                        &raw mut erroroffset,
                        ptr::null(),
                    );
                    check!(!s.code.is_null(), "test pattern compilation");

                    let (mut first, mut last) = (ptr::null(), ptr::null());
                    let rc = api::substring_nametable_scan(
                        s.code,
                        name.as_ptr(),
                        &raw mut first,
                        &raw mut last,
                    );
                    check!(
                        rc > 0 && !first.is_null() && first == last,
                        "pcre2_substring_nametable_scan(entries)"
                    );
                    let null = ptr::null_mut();
                    let rc = api::substring_nametable_scan(s.code, name.as_ptr(), null, null);
                    check!(rc == 1, "pcre2_substring_nametable_scan(number)");
                    last = ptr::null();
                    let rc =
                        api::substring_nametable_scan(s.code, name.as_ptr(), null, &raw mut last);
                    check!(
                        rc == 1 && last.is_null(),
                        "pcre2_substring_nametable_scan(ignored lastptr)"
                    );

                    api::match_data_free(s.match_data);
                    s.match_data = api::match_data_create_from_pattern(s.code, s.gen);
                    check!(!s.match_data.is_null(), "pcre2_match_data_create()");
                    substrings_fresh(s.match_data, &name)?;
                    let rc = api::match_(
                        s.code,
                        subject.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        0,
                        s.match_data,
                        ptr::null(),
                    );
                    check!(rc == 2, "pcre2_match()");

                    let md = s.match_data;
                    let buf = copy_buffer.as_mut_ptr();

                    sizeval = 0;
                    string = ptr::null_mut();
                    let rc = api::substring_get_byname(
                        md,
                        name.as_ptr(),
                        &raw mut string,
                        &raw mut sizeval,
                    );
                    check!(
                        rc == 0
                            && !string.is_null()
                            && sizeval == 2
                            && std::slice::from_raw_parts(string, 3) == units::<U>(b"bc"),
                        "pcre2_substring_get_byname()"
                    );
                    api::substring_free(string);

                    for (size, expected) in [(2, PCRE2_ERROR_NOMEMORY), (3, 0), (4, 0)] {
                        sizeval = size;
                        let rc =
                            api::substring_copy_byname(md, name.as_ptr(), buf, &raw mut sizeval);
                        let size_after = if expected == 0 { 2 } else { size };
                        check!(
                            rc == expected && sizeval == size_after,
                            "pcre2_substring_copy_byname(small buffer)"
                        );
                    }
                    for (size, expected) in [(2, PCRE2_ERROR_NOMEMORY), (3, 0)] {
                        sizeval = size;
                        let rc = api::substring_copy_bynumber(md, 1, buf, &raw mut sizeval);
                        check!(
                            rc == expected && sizeval == 2,
                            "pcre2_substring_copy_bynumber(small buffer)"
                        );
                    }

                    set_mallocs_until_failure(0);
                    sizeval = 0;
                    string = ptr::null_mut();
                    let rc = api::substring_get_byname(
                        md,
                        name.as_ptr(),
                        &raw mut string,
                        &raw mut sizeval,
                    );
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY && string.is_null(),
                        "pcre2_substring_get_byname(small buffer)"
                    );
                    sizeval = 0;
                    let rc = api::substring_get_bynumber(md, 1, &raw mut string, &raw mut sizeval);
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY && string.is_null(),
                        "pcre2_substring_get_bynumber(small buffer)"
                    );
                    set_mallocs_until_failure(i32::MAX);

                    sizeval = 0;
                    let rc = api::substring_length_bynumber(md, 1, &raw mut sizeval);
                    check!(rc == 0 && sizeval == 2, "pcre2_substring_length_bynumber()");
                    let rc = api::substring_length_bynumber(md, 1, ptr::null_mut());
                    check!(rc == 0, "pcre2_substring_length_bynumber()");
                    sizeval = 0;
                    let rc = api::substring_length_byname(md, name.as_ptr(), &raw mut sizeval);
                    check!(rc == 0 && sizeval == 2, "pcre2_substring_length_byname()");
                    let rc = api::substring_length_byname(md, name.as_ptr(), ptr::null_mut());
                    check!(rc == 0, "pcre2_substring_length_byname()");

                    let mut list: *mut *mut U = ptr::null_mut();
                    let mut lengths: *mut usize = ptr::null_mut();
                    let rc = api::substring_list_get(md, &raw mut list, &raw mut lengths);
                    check!(
                        rc == 0 && !list.is_null() && !lengths.is_null(),
                        "pcre2_substring_list_get()"
                    );
                    api::substring_list_free(list);
                    list = ptr::null_mut();
                    let rc = api::substring_list_get(md, &raw mut list, ptr::null_mut());
                    check!(rc == 0 && !list.is_null(), "pcre2_substring_list_get()");
                    api::substring_list_free(list);

                    set_mallocs_until_failure(0);
                    list = ptr::null_mut();
                    let rc = api::substring_list_get(md, &raw mut list, &raw mut lengths);
                    check!(
                        rc == PCRE2_ERROR_NOMEMORY && list.is_null(),
                        "pcre2_substring_list_get()"
                    );
                    set_mallocs_until_failure(i32::MAX);

                    let rc = api::match_(
                        s.code,
                        subject.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        2,
                        0,
                        md,
                        ptr::null(),
                    );
                    check!(rc == PCRE2_ERROR_NOMATCH, "pcre2_match()");
                    sizeval = 4;
                    let rc = api::substring_copy_byname(md, name.as_ptr(), buf, &raw mut sizeval);
                    check!(
                        rc == PCRE2_ERROR_NOMATCH,
                        "pcre2_substring_copy_byname(no match)"
                    );
                    let rc = api::substring_copy_bynumber(md, 1, buf, &raw mut sizeval);
                    check!(
                        rc == PCRE2_ERROR_NOMATCH,
                        "pcre2_substring_copy_bynumber(no match)"
                    );
                    let rc = api::substring_get_byname(
                        md,
                        name.as_ptr(),
                        &raw mut string,
                        &raw mut sizeval,
                    );
                    check!(
                        rc == PCRE2_ERROR_NOMATCH && string.is_null(),
                        "pcre2_substring_get_byname(no match)"
                    );
                    let rc = api::substring_get_bynumber(md, 1, &raw mut string, &raw mut sizeval);
                    check!(
                        rc == PCRE2_ERROR_NOMATCH && string.is_null(),
                        "pcre2_substring_get_bynumber(no match)"
                    );
                }
                Ok(())
            }

            /// The substring functions before any match.
            unsafe fn substrings_fresh(
                md: *mut MatchDataBlock<U>,
                name: &[U],
            ) -> Result<(), &'static str> {
                let fresh = PCRE2_ERROR_FRESHMATCHDATA;
                let name = name.as_ptr();
                let mut copy_buffer = [0 as U; 64];
                let buf = copy_buffer.as_mut_ptr();
                let mut size = 4;
                let mut string: *mut U = ptr::null_mut();
                let mut list: *mut *mut U = ptr::null_mut();
                let mut lengths: *mut usize = ptr::null_mut();
                unsafe {
                    let rc = api::substring_copy_byname(md, name, buf, &raw mut size);
                    check!(rc == fresh, "pcre2_substring_copy_byname(fresh)");
                    let rc = api::substring_copy_bynumber(md, 1, buf, &raw mut size);
                    check!(rc == fresh, "pcre2_substring_copy_bynumber(fresh)");
                    let rc = api::substring_get_byname(md, name, &raw mut string, &raw mut size);
                    check!(
                        rc == fresh && string.is_null(),
                        "pcre2_substring_get_byname(fresh)"
                    );
                    let rc = api::substring_get_bynumber(md, 1, &raw mut string, &raw mut size);
                    check!(
                        rc == fresh && string.is_null(),
                        "pcre2_substring_get_bynumber(fresh)"
                    );
                    let rc = api::substring_length_byname(md, name, &raw mut size);
                    check!(rc == fresh, "pcre2_substring_length_byname(fresh)");
                    let rc = api::substring_length_bynumber(md, 1, &raw mut size);
                    check!(rc == fresh, "pcre2_substring_length_bynumber(fresh)");
                    let rc = api::substring_list_get(md, &raw mut list, &raw mut lengths);
                    check!(
                        rc == fresh && list.is_null() && lengths.is_null(),
                        "pcre2_substring_list_get(fresh)"
                    );
                }
                Ok(())
            }

            /// The functions by name after a match that failed before it
            /// had a pattern to write down.
            unsafe fn substrings_after_early_failure(s: &mut State) -> Result<(), &'static str> {
                let subject = units::<U>(b"abcZ");
                let name = units::<U>(b"N");
                let name = name.as_ptr();
                let mut copy_buffer = [0 as U; 64];
                let mut size = 4;
                let mut string: *mut U = ptr::null_mut();
                unsafe {
                    api::match_data_free(s.match_data);
                    s.match_data = api::match_data_create(10, ptr::null());
                    let md = s.match_data;
                    check!(!md.is_null(), "pcre2_match_data_create(early failure)");
                    let rc = api::match_(s.code, subject.as_ptr(), 4, 10, 0, md, ptr::null());
                    check!(rc == PCRE2_ERROR_BADOFFSET, "pcre2_match(badoffset)");
                    let buf = copy_buffer.as_mut_ptr();
                    let rc = api::substring_copy_byname(md, name, buf, &raw mut size);
                    check!(
                        rc == PCRE2_ERROR_BADOFFSET,
                        "pcre2_substring_copy_byname(early failure)"
                    );
                    let rc = api::substring_get_byname(md, name, &raw mut string, &raw mut size);
                    check!(
                        rc == PCRE2_ERROR_BADOFFSET && string.is_null(),
                        "pcre2_substring_get_byname(early failure)"
                    );
                    let rc = api::substring_length_byname(md, name, &raw mut size);
                    check!(
                        rc == PCRE2_ERROR_BADOFFSET,
                        "pcre2_substring_length_byname(early failure)"
                    );
                }
                Ok(())
            }

            unsafe fn substitute_matched(s: &mut State) -> Result<(), &'static str> {
                let pattern = units::<U>(b"abc");
                let abcz = units::<U>(b"abcZ");
                let mut subject = [0 as U; 6];
                let mut replace = [0 as U; 64];
                let mut sizeval: usize;
                let mut errorcode: c_int = 0;
                let mut erroroffset: usize = 0;
                unsafe {
                    api::code_free(s.code);
                    s.code = api::compile(
                        pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        &raw mut errorcode,
                        &raw mut erroroffset,
                        ptr::null(),
                    );
                    check!(!s.code.is_null(), "test pattern compilation");
                    s.subs_other_code = api::compile(
                        pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        &raw mut errorcode,
                        &raw mut erroroffset,
                        ptr::null(),
                    );
                    check!(!s.subs_other_code.is_null(), "test pattern compilation");
                    api::match_data_free(s.match_data);
                    s.match_data = api::match_data_create_from_pattern(s.code, ptr::null());
                    check!(!s.match_data.is_null(), "pcre2_match_data_create()");

                    subject[..5].copy_from_slice(&abcz);
                    let rc = api::match_(
                        s.code,
                        subject.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        0,
                        s.match_data,
                        ptr::null(),
                    );
                    check!(rc == 1, "pcre2_match()");

                    // Each case: the pattern, where the subject starts, the
                    // offset, the options and the code that it gives.
                    let matched = PCRE2_SUBSTITUTE_MATCHED;
                    let cases: [(*mut CodeBlock<U>, usize, usize, u32, c_int, &'static str); 6] = [
                        (s.code, 0, 0, matched, 1, "pcre2_substitute(baseline)"),
                        (
                            s.code,
                            1,
                            0,
                            matched,
                            PCRE2_ERROR_DIFFSUBSSUBJECT,
                            "pcre2_substitute(moved)",
                        ),
                        (
                            s.code,
                            0,
                            0,
                            matched,
                            PCRE2_ERROR_DIFFSUBSSUBJECT,
                            "pcre2_substitute(extended)",
                        ),
                        (
                            s.code,
                            0,
                            1,
                            matched,
                            PCRE2_ERROR_DIFFSUBSOFFSET,
                            "pcre2_substitute(offset)",
                        ),
                        (
                            s.code,
                            0,
                            0,
                            matched | PCRE2_NOTEMPTY,
                            PCRE2_ERROR_DIFFSUBSOPTIONS,
                            "pcre2_substitute(options)",
                        ),
                        (
                            s.subs_other_code,
                            0,
                            0,
                            matched,
                            PCRE2_ERROR_DIFFSUBSPATTERN,
                            "pcre2_substitute(pattern)",
                        ),
                    ];
                    for (index, (code, start, offset, options, expected, name)) in
                        cases.into_iter().enumerate()
                    {
                        subject[start..start + 5].copy_from_slice(&abcz);
                        if index == 2 {
                            // The same start with a longer subject.
                            subject[4] = U::from_u32(u32::from(b'Y'));
                            subject[5] = 0;
                        }
                        sizeval = replace.len();
                        let rc = api::substitute(
                            code,
                            subject.as_ptr().add(start),
                            PCRE2_ZERO_TERMINATED,
                            offset,
                            options,
                            s.match_data,
                            ptr::null(),
                            ptr::null(),
                            0,
                            replace.as_mut_ptr(),
                            &raw mut sizeval,
                        );
                        check!(rc == expected, name);
                    }
                }
                unsafe { substitute_without_match(s.code, s.match_data) }
            }

            /// Null arguments, and what a substitution that finds no match
            /// leaves in the match data.
            unsafe fn substitute_without_match(
                code: *const CodeBlock<U>,
                md: *mut MatchDataBlock<U>,
            ) -> Result<(), &'static str> {
                let subject = units::<U>(b"abcZ");
                let text = subject.as_ptr();
                let end = PCRE2_ZERO_TERMINATED;
                let matched = PCRE2_SUBSTITUTE_MATCHED;
                let mut replace = [0 as U; 64];
                let out = replace.as_mut_ptr();
                let mut size = 64usize;
                let size = &raw mut size;
                let substitute = |code, text, length, options, size| unsafe {
                    let (context, replacement) = (ptr::null(), ptr::null());
                    api::substitute(
                        code,
                        text,
                        length,
                        0,
                        options,
                        md,
                        context,
                        replacement,
                        0,
                        out,
                        size,
                    )
                };
                let rc = unsafe { api::match_(code, text, end, 0, 0, md, ptr::null()) };
                check!(rc == 1, "pcre2_match()");
                let rc = substitute(ptr::null(), text, end, matched, size);
                check!(rc == PCRE2_ERROR_NULL, "pcre2_substitute(NULL code)");
                let rc = substitute(code, text, end, matched, ptr::null_mut());
                check!(rc == PCRE2_ERROR_NULL, "pcre2_substitute(NULL blength)");

                let at_z = text.wrapping_add(3);
                unsafe { size.write(64) };
                let rc = substitute(code, at_z, end, 0, size);
                check!(rc == 0, "pcre2_substitute(no match)");
                unsafe { size.write(64) };
                let rc = substitute(code, at_z, end, matched, size);
                check!(
                    rc == 0 && unsafe { size.read() == 1 && out.read() == subject[3] },
                    "pcre2_substitute(matched, after no match)"
                );

                // The match data keeps the null subject of the caller.
                unsafe { size.write(64) };
                let rc = substitute(code, ptr::null(), 0, 0, size);
                check!(
                    rc == 0 && unsafe { api::get_subject(md, ptr::null_mut()) }.is_null(),
                    "pcre2_substitute(NULL subject)"
                );
                Ok(())
            }

            /// Compiles `abc` with the default contexts.
            unsafe fn compile_abc() -> *mut CodeBlock<U> {
                let pattern = units::<U>(b"abc");
                let mut errorcode: c_int = 0;
                let mut erroroffset: usize = 0;
                unsafe {
                    api::compile(
                        pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        &raw mut errorcode,
                        &raw mut erroroffset,
                        ptr::null(),
                    )
                }
            }

            /// Serializes compiled `abc` patterns. The bytes go back with
            /// `serialize_free`.
            unsafe fn serialized(count: usize) -> Option<(*mut u8, usize)> {
                let codes: Vec<*mut CodeBlock<U>> =
                    (0..count).map(|_| unsafe { compile_abc() }).collect();
                let mut bytes: *mut u8 = ptr::null_mut();
                let mut size: usize = 0;
                let rc = unsafe {
                    if codes.iter().any(|code| code.is_null()) {
                        -1
                    } else {
                        api::serialize_encode(
                            codes.as_ptr().cast(),
                            count as i32,
                            &raw mut bytes,
                            &raw mut size,
                            ptr::null(),
                        )
                    }
                };
                for code in codes {
                    unsafe { api::code_free(code) };
                }
                (rc == count as i32 && !bytes.is_null()).then_some((bytes, size))
            }

            /// The three ways out of `pcre2_serialize_decode()` after an
            /// error, and a failure on the second of two patterns.
            unsafe fn serialize_decode_cleanup() -> Result<(), &'static str> {
                let Some((bytes, size)) = (unsafe { serialized(1) }) else {
                    return Err("serialize setup");
                };
                let result = unsafe {
                    encode_errors()
                        .and_then(|()| decode_unaligned(bytes, size))
                        .and_then(|()| decode_bad_counts(bytes))
                        .and_then(|()| decode_one(bytes, size))
                };
                unsafe { api::serialize_free(bytes) };
                result?;

                let Some((bytes, size)) = (unsafe { serialized(2) }) else {
                    return Err("serialize setup (multi-code encode)");
                };
                let result = unsafe { decode_second_bad(bytes, size) };
                unsafe { api::serialize_free(bytes) };
                result
            }

            /// An error of the encoder gives no data.
            unsafe fn encode_errors() -> Result<(), &'static str> {
                let code = unsafe { compile_abc() };
                check!(!code.is_null(), "serialize setup");
                let encode = |list, count| {
                    let mut bytes: *mut u8 = ptr::dangling_mut();
                    let mut size = 999usize;
                    let rc = unsafe {
                        api::serialize_encode(
                            list,
                            count,
                            &raw mut bytes,
                            &raw mut size,
                            ptr::null(),
                        )
                    };
                    (rc, bytes.is_null(), size)
                };
                let without_codes = encode(ptr::null(), 1);
                let zero_codes = encode((&raw const code).cast(), 0);
                unsafe { api::code_free(code) };
                check!(
                    without_codes == (PCRE2_ERROR_NULL, true, 0),
                    "pcre2_serialize_encode(null codes)"
                );
                check!(
                    zero_codes == (PCRE2_ERROR_BADDATA, true, 0),
                    "pcre2_serialize_encode(zero codes)"
                );
                Ok(())
            }

            /// The data can start at any byte.
            unsafe fn decode_unaligned(bytes: *const u8, size: usize) -> Result<(), &'static str> {
                let data = unsafe { std::slice::from_raw_parts(bytes, size) };
                let mut shifted = vec![0u8; size + SERIALIZED_HEADER];
                for offset in 0..SERIALIZED_HEADER {
                    shifted[offset..offset + size].copy_from_slice(data);
                    let start = shifted[offset..].as_ptr();
                    let mut decoded: [*mut CodeBlock<U>; 1] = [ptr::null_mut()];
                    check!(
                        unsafe { api::serialize_get_number_of_codes(start) } == 1,
                        "serialized count at arbitrary byte alignment"
                    );
                    let rc = unsafe {
                        api::serialize_decode(decoded.as_mut_ptr(), 1, start, ptr::null())
                    };
                    check!(
                        rc == 1 && !decoded[0].is_null(),
                        "decode at arbitrary byte alignment"
                    );
                    unsafe { api::code_free(decoded[0]) };
                }
                Ok(())
            }

            /// Data without patterns gives an error and leaves the list.
            unsafe fn decode_bad_counts(bytes: *mut u8) -> Result<(), &'static str> {
                let marker = ptr::dangling_mut::<CodeBlock<U>>();
                let mut decoded = [marker];
                let at = NUMBER_OF_CODES_OFFSET;
                let saved = unsafe { clear::<4>(bytes, at) };
                let found = [0, -1, i32::MIN].map(|count: i32| unsafe {
                    restore(bytes, at, count.to_ne_bytes());
                    (
                        api::serialize_get_number_of_codes(bytes),
                        api::serialize_decode(decoded.as_mut_ptr(), 1, bytes, ptr::null()),
                    )
                });
                unsafe { restore(bytes, at, saved) };
                let bad = PCRE2_ERROR_BADSERIALIZEDDATA;
                check!(
                    found.iter().all(|&(count, _)| count == bad),
                    "serialized count sanity check"
                );
                check!(
                    found.iter().all(|&(_, rc)| rc == bad) && decoded == [marker],
                    "decode count error leaves output unchanged"
                );
                Ok(())
            }

            unsafe fn decode_one(bytes: *mut u8, size: usize) -> Result<(), &'static str> {
                if size < SERIALIZED_TABLES_END + MAGIC_OFFSET + 4 {
                    return Err("serialize setup");
                }
                let mut decoded: [*mut CodeBlock<U>; 1] = [ptr::null_mut()];

                // A block that is no larger than its header.
                let at = SERIALIZED_TABLES_END + BLOCKSIZE_OFFSET;
                let saved = unsafe { clear::<8>(bytes, at) };
                let rc =
                    unsafe { api::serialize_decode(decoded.as_mut_ptr(), 1, bytes, ptr::null()) };
                unsafe { restore(bytes, at, saved) };
                check!(
                    rc == PCRE2_ERROR_BADSERIALIZEDDATA && decoded[0].is_null(),
                    "pcre2_serialize_decode(bad blocksize)"
                );

                // No memory for the pattern after the tables.
                set_mallocs_until_failure(2);
                let context =
                    api::general_context_create(Some(my_malloc), Some(my_free), ptr::null_mut());
                if context.is_null() {
                    return Err("general_context for serialize test");
                }
                let rc = unsafe { api::serialize_decode(decoded.as_mut_ptr(), 1, bytes, context) };
                set_mallocs_until_failure(i32::MAX);
                unsafe { api::general_context_free(context) };
                check!(
                    rc == PCRE2_ERROR_NOMEMORY && decoded[0].is_null(),
                    "pcre2_serialize_decode(malloc failure)"
                );

                // A bad magic number.
                let at = SERIALIZED_TABLES_END + MAGIC_OFFSET;
                let saved = unsafe { clear::<4>(bytes, at) };
                let rc =
                    unsafe { api::serialize_decode(decoded.as_mut_ptr(), 1, bytes, ptr::null()) };
                unsafe { restore(bytes, at, saved) };
                check!(
                    rc == PCRE2_ERROR_BADSERIALIZEDDATA && decoded[0].is_null(),
                    "pcre2_serialize_decode(goto 3)"
                );
                Ok(())
            }

            unsafe fn decode_second_bad(bytes: *mut u8, size: usize) -> Result<(), &'static str> {
                let first = SERIALIZED_TABLES_END + BLOCKSIZE_OFFSET;
                let first_size = if first + 8 <= size {
                    usize::from_ne_bytes(unsafe { ptr::read_unaligned(bytes.add(first).cast()) })
                } else {
                    usize::MAX
                };
                let Some(at) = first_size
                    .checked_add(first)
                    .filter(|at| at.checked_add(8).is_some_and(|end| end <= size))
                else {
                    return Err("serialize setup (multi-code encode)");
                };
                let saved = unsafe { clear::<8>(bytes, at) };
                let mut decoded: [*mut CodeBlock<U>; 2] = [ptr::null_mut(); 2];
                let rc =
                    unsafe { api::serialize_decode(decoded.as_mut_ptr(), 2, bytes, ptr::null()) };
                unsafe { restore(bytes, at, saved) };
                check!(
                    rc == PCRE2_ERROR_BADSERIALIZEDDATA
                        && decoded[0].is_null()
                        && decoded[1].is_null(),
                    "pcre2_serialize_decode(regression stale dst_re)"
                );
                Ok(())
            }
        }
    };
}

unittest_width!(bits8, u8, bits16, u16, true);
unittest_width!(bits16, u16, bits8, u8, false);
unittest_width!(bits32, u32, bits8, u8, false);

#[cfg(test)]
mod tests {
    #[test]
    fn the_unit_tests_of_the_original_pass_in_every_width() {
        for width in [8, 16, 32] {
            assert_eq!(super::unittest(width), Ok(()), "width {width}");
        }
    }
}
