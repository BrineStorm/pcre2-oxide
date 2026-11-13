//! Compiled patterns. After `pcre2_compile()` and `pcre2_code_free()` of
//! pcre2_compile.c, pcre2_pattern_info.c and the copies of a pattern in
//! pcre2_compile.c.

use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::Arc;

use pcre2_rs::internal::{COMPILE_ERROR_BASE, MAGIC_NUMBER};
use pcre2_rs::{
    callout_enumerate, compile, pattern_info, Code, CodeUnit, PatternInfo, PCRE2_ERROR_BADMAGIC,
    PCRE2_ERROR_BADMODE, PCRE2_ERROR_BADOPTION, PCRE2_ERROR_NULL, PCRE2_ERROR_UNSET,
    PCRE2_INFO_ALLOPTIONS, PCRE2_INFO_EXTRAOPTIONS, PCRE2_INFO_FIRSTBITMAP, PCRE2_INFO_FRAMESIZE,
    PCRE2_INFO_JITSIZE, PCRE2_INFO_NAMETABLE, PCRE2_INFO_SIZE,
};

use crate::allocator::with_memctl_checked;
use crate::context::CompileContext;
use crate::memctl;
use crate::strings::{units, within};

/// `pcre2_code`. The magic number and the bit of the width of its code
/// units come first in every width, as in `pcre2_real_code`, so that a
/// pattern of another width is refused with `PCRE2_ERROR_BADMODE`.
#[repr(C)]
pub struct CodeBlock<U: CodeUnit> {
    magic_number: u32,
    mode: u32,
    pub code: Code<U>,
    /// The block of the character tables that the patterns of one
    /// deserialization share, freed with the last of them.
    pub shared_tables: Option<Arc<SharedTables>>,
}

impl<U: CodeUnit> CodeBlock<U> {
    pub fn new(code: Code<U>) -> Self {
        CodeBlock {
            magic_number: MAGIC_NUMBER,
            mode: U::WIDTH / 8,
            code,
            shared_tables: None,
        }
    }

    /// A pattern that shares a block of tables with others.
    pub fn with_tables(code: Code<U>, shared_tables: Option<Arc<SharedTables>>) -> Self {
        CodeBlock {
            shared_tables,
            ..CodeBlock::new(code)
        }
    }
}

/// The character tables of deserialized patterns in a block of the memory
/// functions of the general context. The original gets them before the
/// patterns and frees them when the count of patterns that use them drops
/// to zero, pcre2_serialize.c and `pcre2_code_free()`.
pub struct SharedTables(*mut u8);

impl SharedTables {
    /// A block of the size that the original asks for, the tables with the
    /// count of references after them. Nothing when there is no memory.
    pub fn new(memctl: &memctl::Memctl, tables: &[u8]) -> Option<SharedTables> {
        let block = memctl::malloc(memctl, tables.len() + size_of::<usize>());
        if block.is_null() {
            return None;
        }
        // SAFETY: the block has room for the tables.
        unsafe { ptr::copy_nonoverlapping(tables.as_ptr(), block, tables.len()) };
        Some(SharedTables(block))
    }
}

impl Drop for SharedTables {
    fn drop(&mut self) {
        // SAFETY: the block came from `memctl::malloc` and only this frees it.
        unsafe { memctl::free(self.0) }
    }
}

// SAFETY: the block is never written after it is made, and freeing it goes
// through the functions that its header names.
unsafe impl Send for SharedTables {}
unsafe impl Sync for SharedTables {}

/// The pattern of a pointer of the caller, after the checks of the
/// original for null, for the magic number and for the width.
///
/// # Safety
///
/// `code` is null or a live pattern of some width.
pub unsafe fn code_ref<'a, U: CodeUnit>(code: *const CodeBlock<U>) -> Result<&'a Code<U>, c_int> {
    if code.is_null() {
        return Err(PCRE2_ERROR_NULL);
    }
    // SAFETY: the two words come first in a pattern of every width.
    let (magic_number, mode) =
        unsafe { (code.cast::<u32>().read(), code.cast::<u32>().add(1).read()) };
    if magic_number != MAGIC_NUMBER {
        return Err(PCRE2_ERROR_BADMAGIC);
    }
    if mode & (U::WIDTH / 8) == 0 {
        return Err(PCRE2_ERROR_BADMODE);
    }
    // SAFETY: the pattern has this width.
    Ok(unsafe { &(*code).code })
}

/// `pcre2_compile()`.
///
/// # Safety
///
/// The pointers are null or valid, the pattern as for `units`.
pub unsafe fn compile_pattern<U: CodeUnit>(
    pattern: *const U,
    length: usize,
    options: u32,
    errorcode: *mut c_int,
    erroroffset: *mut usize,
    ccontext: *const CompileContext,
) -> *mut CodeBlock<U> {
    // SAFETY: the caller promises valid pointers.
    let (Some(errorcode), Some(erroroffset)) = (unsafe { errorcode.as_mut() }, unsafe {
        erroroffset.as_mut()
    }) else {
        // SAFETY: as above.
        unsafe {
            if let Some(errorcode) = errorcode.as_mut() {
                *errorcode = COMPILE_ERROR_BASE + 120;
            }
            if let Some(erroroffset) = erroroffset.as_mut() {
                *erroroffset = 0;
            }
        }
        return ptr::null_mut();
    };
    *errorcode = COMPILE_ERROR_BASE;
    *erroroffset = 0;
    if pattern.is_null() && length != 0 {
        *errorcode = COMPILE_ERROR_BASE + 16;
        return ptr::null_mut();
    }
    // SAFETY: the caller promises the pattern.
    let pattern = unsafe { units(pattern, length) };
    // SAFETY: the caller promises a live context or null. The header of
    // the context lies before it, out of the reach of a reference.
    let (context, memctl) = unsafe { (ccontext.as_ref(), memctl::memctl_or_default(ccontext)) };
    let (block, no_memory) = with_memctl_checked(memctl, || {
        // The compiler works with a copy of the context, so that its guard
        // may change the context, and with the tables that the context
        // points to now.
        // SAFETY: the caller promises the tables of the context.
        let inner = context.map(|context| unsafe { context.for_compile() });
        match compile(pattern, options, inner.as_ref()) {
            Ok(code) => {
                let block = memctl::new_object(&memctl, || CodeBlock::new(code));
                if block.is_null() {
                    *errorcode = COMPILE_ERROR_BASE + 21;
                }
                block
            }
            Err(error) => {
                *errorcode = error.code;
                *erroroffset = error.offset;
                ptr::null_mut()
            }
        }
    });
    if no_memory {
        // SAFETY: the block is null or was made above.
        unsafe { memctl::free_object(block) };
        *errorcode = COMPILE_ERROR_BASE + 21;
        *erroroffset = 0;
        return ptr::null_mut();
    }
    block
}

/// A copy of a pattern with the memory functions of the pattern, for
/// `pcre2_code_copy()` and `pcre2_code_copy_with_tables()`. Null and a
/// pattern of another width give null.
///
/// # Safety
///
/// `code` is null or a live pattern.
pub unsafe fn code_copy<U: CodeUnit>(
    code: *const CodeBlock<U>,
    with_tables: bool,
) -> *mut CodeBlock<U> {
    // SAFETY: the caller promises a live pattern.
    let Ok(source) = (unsafe { code_ref(code) }) else {
        return ptr::null_mut();
    };
    // SAFETY: the pattern is a block of the interface.
    let memctl = unsafe { memctl::memctl_of(code.cast()) };
    let (block, no_memory) = with_memctl_checked(memctl, || {
        let (copy, shared_tables) = if with_tables {
            (source.copy_with_tables(), None)
        } else {
            // A copy shares the tables of a deserialized pattern, whose
            // count of references the original raises.
            // SAFETY: the pattern was checked above.
            (source.clone(), unsafe { (*code).shared_tables.clone() })
        };
        memctl::new_object(&memctl, || CodeBlock::with_tables(copy, shared_tables))
    });
    if no_memory {
        // SAFETY: the block is null or was made above.
        unsafe { memctl::free_object(block) };
        return ptr::null_mut();
    }
    block
}

/// The size of the field that `pcre2_pattern_info()` fills in for a
/// request without a field. The original answers it before it looks at
/// the pattern.
fn info_size(what: u32) -> Option<usize> {
    match what {
        PCRE2_INFO_FIRSTBITMAP | PCRE2_INFO_NAMETABLE => Some(size_of::<*const u8>()),
        PCRE2_INFO_JITSIZE | PCRE2_INFO_SIZE | PCRE2_INFO_FRAMESIZE => Some(size_of::<usize>()),
        PCRE2_INFO_ALLOPTIONS..=PCRE2_INFO_EXTRAOPTIONS => Some(size_of::<u32>()),
        _ => None,
    }
}

/// `pcre2_pattern_info()`.
///
/// # Safety
///
/// `code` is null or a live pattern, and `field` is null or has room for
/// the information.
pub unsafe fn info<U: CodeUnit>(code: *const CodeBlock<U>, what: u32, field: *mut c_void) -> c_int {
    if field.is_null() {
        if let Some(size) = info_size(what) {
            return size as c_int;
        }
    }
    // SAFETY: the caller promises a live pattern.
    let code = match unsafe { code_ref(code) } {
        Ok(code) => code,
        Err(error) => return error,
    };
    let info = match pattern_info(code, what) {
        Ok(info) => info,
        Err(error) => return error,
    };
    if field.is_null() {
        return PCRE2_ERROR_BADOPTION;
    }
    // SAFETY: the caller promises room for the information.
    unsafe {
        match info {
            PatternInfo::Number(value) => field.cast::<u32>().write_unaligned(value),
            PatternInfo::Size(value) => field.cast::<usize>().write_unaligned(value),
            PatternInfo::Bitmap(map) => field
                .cast::<*const u8>()
                .write_unaligned(map.map_or(ptr::null(), |map| map.as_ptr())),
            PatternInfo::NameTable(table) => {
                field.cast::<*const U>().write_unaligned(table.as_ptr())
            }
            PatternInfo::Unset => {
                field.cast::<u32>().write_unaligned(u32::MAX);
                return PCRE2_ERROR_UNSET;
            }
        }
    }
    0
}

/// `pcre2_callout_enumerate_block`.
#[repr(C)]
pub struct CalloutEnumerateBlock<U> {
    pub version: u32,
    pub pattern_position: usize,
    pub next_item_length: usize,
    pub callout_number: u32,
    pub callout_string_offset: usize,
    pub callout_string_length: usize,
    pub callout_string: *const U,
}

/// The function of `pcre2_callout_enumerate()`.
pub type EnumerateFn<U> = unsafe extern "C" fn(*mut CalloutEnumerateBlock<U>, *mut c_void) -> c_int;

/// `pcre2_callout_enumerate()`. The string of a callout with a string is
/// followed by a zero in the code, as in the original.
///
/// # Safety
///
/// `code` is null or a live pattern, and the function can be called with
/// `data`.
pub unsafe fn enumerate<U: CodeUnit>(
    code: *const CodeBlock<U>,
    callback: Option<EnumerateFn<U>>,
    data: *mut c_void,
) -> c_int {
    // SAFETY: the caller promises a live pattern.
    let code = match unsafe { code_ref(code) } {
        Ok(code) => code,
        Err(error) => return error,
    };
    let Some(callback) = callback else {
        return PCRE2_ERROR_NULL;
    };
    let pattern_code = &code.real_code().code;
    callout_enumerate(code, |block| {
        let mut block = CalloutEnumerateBlock {
            version: block.version,
            pattern_position: block.pattern_position,
            next_item_length: block.next_item_length,
            callout_number: block.callout_number,
            callout_string_offset: block.callout_string_offset,
            callout_string_length: block.callout_string.map_or(0, <[U]>::len),
            callout_string: block
                .callout_string
                .map_or(ptr::null(), |string| within(pattern_code, string)),
        };
        // SAFETY: the caller promises the function.
        unsafe { callback(&mut block, data) }
    })
}

/// The size of the field that `info()` writes for a piece of information.
#[cfg(test)]
fn field_size<U: CodeUnit>(info: &PatternInfo<'_, U>) -> usize {
    match info {
        PatternInfo::Number(_) | PatternInfo::Unset => size_of::<u32>(),
        PatternInfo::Size(_) => size_of::<usize>(),
        PatternInfo::Bitmap(_) | PatternInfo::NameTable(_) => size_of::<*const U>(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sizes that `info()` gives without a field are those of the
    /// fields that it writes, for every piece of information.
    #[test]
    fn sizes_without_a_field_match_the_written_fields() {
        let code = compile::<u8>(b"(*LIMIT_HEAP=10)(?<n>a)b", 0, None).unwrap();
        // The values go past the last piece of information.
        for what in 0..64 {
            match pattern_info(&code, what) {
                Ok(info) => assert_eq!(info_size(what), Some(field_size(&info)), "{what}"),
                Err(_) => assert_eq!(info_size(what), None, "{what}"),
            }
        }
    }
}
