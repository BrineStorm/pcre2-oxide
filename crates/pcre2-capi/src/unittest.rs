//! The unit tests of `pcre2test -unittest`, after `unittest()` of
//! pcre2test_inc.h. They call the C interface for one width with error and
//! edge cases that the test files do not reach, and stop at the first check
//! that fails, whose name they return. The tests of JIT are left out, as in
//! a build of the original without it.

use std::alloc::{alloc, dealloc, Layout};
use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::atomic::{AtomicI32, Ordering};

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
const SERIALIZED_TABLES_END: usize = 16 + 1088;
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
                    compile_and_match_data(s)?;
                    info_and_posix(s)?;
                    messages_tables_callouts(s)?;
                    substrings(s)?;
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
                let rc = unsafe { api::config(PCRE2_CONFIG_UNICODE_VERSION, null) };
                check!(rc > 4, "pcre2_config(NULL)");
                let rc = unsafe { api::config(PCRE2_CONFIG_VERSION, null) };
                check!(rc > 4, "pcre2_config(NULL)");

                let mut uval = 0u32;
                let field = (&raw mut uval).cast();
                let rc = unsafe { api::config(PCRE2_CONFIG_MATCHLIMIT, field) };
                check!(rc == 0, "pcre2_config(PCRE2_CONFIG_MATCHLIMIT)");
                let rc = unsafe { api::config(999, null) };
                check!(rc == PCRE2_ERROR_BADOPTION, "pcre2_config(bad option)");
                let rc = unsafe { api::config(999, field) };
                check!(rc == PCRE2_ERROR_BADOPTION, "pcre2_config(bad option)");
                let rc = unsafe { api::config(PCRE2_CONFIG_STACKRECURSE, field) };
                check!(rc == 0, "pcre2_config(PCRE2_CONFIG_STACKRECURSE)");
                let rc = unsafe { api::config(PCRE2_CONFIG_LINKSIZE, field) };
                check!(rc == 0, "pcre2_config(PCRE2_CONFIG_LINKSIZE)");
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

                    let rc = api::set_compile_extra_options(s.pat, 0);
                    check!(rc == 0, "pcre2_set_compile_extra_options()");
                    let rc = api::set_max_pattern_length(s.pat, 10);
                    check!(rc == 0, "pcre2_set_max_pattern_length()");
                    let rc = api::set_max_pattern_compiled_length(s.pat, 256);
                    check!(rc == 0, "pcre2_set_max_pattern_compiled_length()");
                    let rc = api::set_max_varlookbehind(s.pat, 0);
                    check!(rc == 0, "pcre2_set_max_varlookbehind()");
                    let rc = api::set_offset_limit(s.dat, 0);
                    check!(rc == 0, "pcre2_set_offset_limit()");
                    let rc = api::set_bsr(s.pat, 999);
                    check!(rc == PCRE2_ERROR_BADDATA, "pcre2_set_bsr()");
                    let rc = api::set_newline(s.pat, 999);
                    check!(rc == PCRE2_ERROR_BADDATA, "pcre2_set_newline()");
                    let rc = api::set_recursion_limit(s.dat, 10);
                    check!(rc == 0, "pcre2_set_recursion_limit()");
                    let rc =
                        api::set_recursion_memory_management(s.dat, None, None, ptr::null_mut());
                    check!(rc == 0, "pcre2_set_recursion_memory_management()");
                    let rc = api::set_optimize(ptr::null_mut(), PCRE2_OPTIMIZATION_NONE);
                    check!(rc == PCRE2_ERROR_NULL, "pcre2_set_optimize(null)");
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
                        api::get_match_data_size(s.match_data) >= 2,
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

                    let rc = api::match_(
                        s.code,
                        pattern.as_ptr(),
                        PCRE2_ZERO_TERMINATED,
                        0,
                        PCRE2_COPY_MATCHED_SUBJECT,
                        s.match_data,
                        ptr::null(),
                    );
                    check!(rc == 1, "pcre2_match()");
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

            unsafe fn messages_tables_callouts(s: &mut State) -> Result<(), &'static str> {
                let mut buffer = [0 as U; 256];
                let invalid = s.invalid_code.as_ptr().cast::<CodeBlock<U>>();
                let mut errorcode: c_int = 0;
                let mut erroroffset: usize = 0;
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

                    let tables = api::maketables(ptr::null());
                    check!(!tables.is_null(), "pcre2_maketables(null)");
                    api::maketables_free(ptr::null(), tables);
                    let tables = api::maketables(s.gen);
                    check!(!tables.is_null(), "pcre2_maketables()");
                    api::maketables_free(s.gen, tables);
                    set_mallocs_until_failure(0);
                    let tables = api::maketables(s.gen);
                    check!(tables.is_null(), "pcre2_maketables()");
                    set_mallocs_until_failure(i32::MAX);

                    let void = Some(enumerate_void::<U> as crate::compile::EnumerateFn<U>);
                    let fail = Some(enumerate_fail::<U> as crate::compile::EnumerateFn<U>);
                    let rc = api::callout_enumerate(ptr::null(), void, ptr::null_mut());
                    check!(rc == PCRE2_ERROR_NULL, "pcre2_callout_enumerate(null)");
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
                    api::match_data_free(s.match_data);
                    s.match_data = api::match_data_create_from_pattern(s.code, s.gen);
                    check!(!s.match_data.is_null(), "pcre2_match_data_create()");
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
                let result = unsafe { decode_one(bytes, size) };
                unsafe { api::serialize_free(bytes) };
                result?;

                let Some((bytes, size)) = (unsafe { serialized(2) }) else {
                    return Err("serialize setup (multi-code encode)");
                };
                let result = unsafe { decode_second_bad(bytes, size) };
                unsafe { api::serialize_free(bytes) };
                result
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
