//! The build settings, error messages, character tables and the functions
//! of the JIT compiler. After pcre2_config.c, pcre2_error.c,
//! pcre2_maketables.c and the build of pcre2_jit_compile.c without JIT.

use std::ffi::{c_int, c_void};
use std::io::Write;
use std::ptr;

use pcre2_oxide::raw::config::{
    BSR_DEFAULT, HEAP_LIMIT, LINK_SIZE, MATCH_LIMIT, MATCH_LIMIT_DEPTH, NEWLINE_DEFAULT,
    PARENS_NEST_LIMIT, UNICODE_VERSION,
};
use pcre2_oxide::raw::internal::TABLES_LENGTH;
use pcre2_oxide::raw::*;

use crate::compile::{code_ref, CodeBlock};
use crate::context::{memctl_from, GeneralContext};
use crate::locale::locale_tables;
use crate::strings::room;

/// `pcre2_config()`. A string is written in code units of the width, and
/// its length with the zero is returned.
///
/// # Safety
///
/// `field` is null or has room for the value.
pub unsafe fn config<U: CodeUnit>(what: u32, field: *mut c_void) -> c_int {
    let mut version;
    let value = match what {
        PCRE2_CONFIG_BSR => BSR_DEFAULT,
        PCRE2_CONFIG_COMPILED_WIDTHS => 0b111,
        PCRE2_CONFIG_DEPTHLIMIT => MATCH_LIMIT_DEPTH,
        PCRE2_CONFIG_EFFECTIVE_LINKSIZE => (U::LINK_SIZE * U::WIDTH as usize / 8) as u32,
        PCRE2_CONFIG_HEAPLIMIT => HEAP_LIMIT,
        PCRE2_CONFIG_JIT | PCRE2_CONFIG_NEVER_BACKSLASH_C | PCRE2_CONFIG_STACKRECURSE => 0,
        PCRE2_CONFIG_LINKSIZE => LINK_SIZE as u32,
        PCRE2_CONFIG_MATCHLIMIT => MATCH_LIMIT,
        PCRE2_CONFIG_NEWLINE => NEWLINE_DEFAULT,
        PCRE2_CONFIG_PARENSLIMIT => PARENS_NEST_LIMIT,
        PCRE2_CONFIG_TABLES_LENGTH => TABLES_LENGTH as u32,
        PCRE2_CONFIG_UNICODE => 1,
        PCRE2_CONFIG_UNICODE_VERSION | PCRE2_CONFIG_VERSION => {
            // The text is made on the stack, as the original asks for no
            // memory here.
            version = [0u8; 32];
            let mut rest = &mut version[..];
            let _ = write!(rest, "{PCRE2_MAJOR}.{PCRE2_MINOR} {PCRE2_DATE}");
            let room = rest.len();
            let written = version.len() - room;
            let text = if what == PCRE2_CONFIG_VERSION {
                &version[..written]
            } else {
                UNICODE_VERSION.as_bytes()
            };
            if !field.is_null() {
                let field = field.cast::<U>();
                for (i, &byte) in text.iter().chain(&[0]).enumerate() {
                    // SAFETY: the caller promises room for the string.
                    unsafe { field.add(i).write_unaligned(U::from_u32(byte.into())) };
                }
            }
            return text.len() as c_int + 1;
        }
        // The target of the JIT compiler, which is absent.
        _ => return PCRE2_ERROR_BADOPTION,
    };
    if field.is_null() {
        return size_of::<u32>() as c_int;
    }
    // SAFETY: the caller promises room for the value.
    unsafe { field.cast::<u32>().write_unaligned(value) };
    0
}

/// `pcre2_get_error_message()`.
///
/// # Safety
///
/// `buffer` is null or has room for `size` units.
pub unsafe fn error_message<U: CodeUnit>(enumber: c_int, buffer: *mut U, size: usize) -> c_int {
    // SAFETY: the caller promises the room.
    get_error_message(enumber, unsafe { room(buffer, size) })
}

/// `pcre2_maketables()`. The tables are those of the current locale of the
/// C library. The caller frees them with `pcre2_maketables_free()`.
///
/// # Safety
///
/// `gcontext` is null or a live general context.
pub unsafe fn make_tables(gcontext: *const GeneralContext) -> *const u8 {
    // SAFETY: the caller promises a live context. The tables are one block
    // of their size, which the caller gives back with the same context.
    let block = unsafe { memctl_from(gcontext) }.request(TABLES_LENGTH);
    if !block.is_null() {
        let tables = locale_tables();
        // SAFETY: the block has room for the tables.
        unsafe { ptr::copy_nonoverlapping(tables.as_ptr(), block, TABLES_LENGTH) };
    }
    block
}

/// `pcre2_maketables_free()`. The tables go back to the memory functions
/// of the context, which must be the ones they came from.
///
/// # Safety
///
/// `gcontext` is null or a live general context, and `tables` is null or
/// came from `pcre2_maketables()` with the same functions and was not
/// freed.
pub unsafe fn free_tables(gcontext: *const GeneralContext, tables: *const u8) {
    if tables.is_null() {
        return;
    }
    // SAFETY: the caller promises the context and the tables.
    unsafe { memctl_from(gcontext).give_back(tables.cast_mut()) }
}

/// `pcre2_jit_compile()` of a build without JIT. It checks the options and
/// takes over `PCRE2_JIT_INVALID_UTF` into the pattern, so that matching
/// supports invalid UTF, before it refuses.
///
/// # Safety
///
/// `code` is null or a live pattern.
pub unsafe fn jit_compile<U: CodeUnit>(code: *mut CodeBlock<U>, options: u32) -> c_int {
    const PUBLIC_JIT_COMPILE_OPTIONS: u32 = PCRE2_JIT_COMPLETE
        | PCRE2_JIT_PARTIAL_SOFT
        | PCRE2_JIT_PARTIAL_HARD
        | PCRE2_JIT_INVALID_UTF;
    if options & PCRE2_JIT_TEST_ALLOC != 0 {
        return if options == PCRE2_JIT_TEST_ALLOC {
            PCRE2_ERROR_JIT_UNSUPPORTED
        } else {
            PCRE2_ERROR_JIT_BADOPTION
        };
    }
    // SAFETY: the caller promises a live pattern.
    if let Err(error) = unsafe { code_ref(code.cast_const()) } {
        return error;
    }
    if options & !PUBLIC_JIT_COMPILE_OPTIONS != 0 {
        return PCRE2_ERROR_JIT_BADOPTION;
    }
    if options & PCRE2_JIT_INVALID_UTF != 0 {
        // SAFETY: the caller promises a live pattern, which no call reads
        // meanwhile.
        unsafe { (*code).header.overall_options |= PCRE2_MATCH_INVALID_UTF };
    }
    PCRE2_ERROR_JIT_BADOPTION
}
