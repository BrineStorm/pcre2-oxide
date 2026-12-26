//! Compiled patterns. After `pcre2_compile()` and `pcre2_code_free()` of
//! pcre2_compile.c, pcre2_pattern_info.c and the copies of a pattern in
//! pcre2_compile.c.

use std::ffi::{c_int, c_void};
use std::marker::PhantomData;
use std::mem::{offset_of, size_of};
use std::ptr;

use pcre2_oxide::raw::internal::{
    Header, RealCode, COMPILE_ERROR_BASE, DEFAULT_TABLES, MAGIC_NUMBER, PCRE2_DEREF_TABLES,
    TABLES_LENGTH,
};
use pcre2_oxide::raw::{
    callout_enumerate, compile_parts, pattern_info, CodeUnit, CompileParts, Compiled, GuardFn,
    PatternInfo, PCRE2_ERROR_BADMAGIC, PCRE2_ERROR_BADMODE, PCRE2_ERROR_BADOPTION,
    PCRE2_ERROR_NULL, PCRE2_ERROR_UNSET, PCRE2_INFO_ALLOPTIONS, PCRE2_INFO_EXTRAOPTIONS,
    PCRE2_INFO_FIRSTBITMAP, PCRE2_INFO_FRAMESIZE, PCRE2_INFO_JITSIZE, PCRE2_INFO_NAMETABLE,
    PCRE2_INFO_SIZE,
};

use crate::context::CompileContext;
use crate::memctl::Memctl;
use crate::strings::{units, within};

/// The bytes that five pointers of the target take less than 64-bit ones.
const UNUSED: usize = 40 - 5 * size_of::<usize>();

/// `pcre2_real_code`, which the block of a compiled pattern starts with,
/// in the layout of the original. The table of names, the lists of
/// characters and the code follow it in the block, where the library wrote
/// them. The block is one request to the memory functions at its start.
#[repr(C)]
pub struct CodeBlock<U: CodeUnit> {
    pub memctl: Memctl,
    /// The character tables. They belong to the caller, or to the library
    /// when the pattern has no context. With `PCRE2_DEREF_TABLES` they are
    /// a block of the pattern and of its copies, see `TABLES_BLOCK_SIZE`.
    pub tables: *const u8,
    /// The JIT code of the original, which the port leaves null.
    pub executable_jit: *mut c_void,
    /// The library keeps the 64-bit layout on every target, so the five
    /// pointers have the room of 64-bit ones.
    unused: [u8; UNUSED],
    pub header: Header,
    units: PhantomData<U>,
}

// The layout of `pcre2_real_code` in pcre2_intmodedep.h.
const _: () = assert!(
    size_of::<CodeBlock<u8>>() == 152
        && offset_of!(CodeBlock<u8>, tables) == 3 * size_of::<usize>()
        && offset_of!(CodeBlock<u8>, executable_jit) == 4 * size_of::<usize>()
        && offset_of!(CodeBlock<u8>, header) == 40
);

/// The size of the block of the tables of a pattern with
/// `PCRE2_DEREF_TABLES`. The count of the patterns that use the tables
/// follows them, and the block is freed with the last of those patterns,
/// pcre2_serialize.c and `pcre2_code_free()`.
pub const TABLES_BLOCK_SIZE: usize = TABLES_LENGTH + size_of::<usize>();

/// The bytes of padding at the end of `pcre2_real_code`, which the original
/// sets to 0xcd so that serialized patterns have no undefined bytes.
const PADDING: usize = size_of::<Header>() - offset_of!(Header, optimization_flags) - 4;

/// A live pattern of the width `U` in its block, for the functions of the
/// library, which read it through the view that it gives on each call. It
/// is the address of the block alone, as a call passes it on several times.
pub struct Pattern<'a, U: CodeUnit> {
    code: *const CodeBlock<U>,
    block: PhantomData<&'a CodeBlock<U>>,
}

impl<U: CodeUnit> Clone for Pattern<'_, U> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<U: CodeUnit> Copy for Pattern<'_, U> {}

impl<U: CodeUnit> Pattern<'_, U> {
    /// The pattern in a block. The original trusts the header of a block
    /// with the magic number, and so does the port.
    ///
    /// # Safety
    ///
    /// `code` is a pattern of this width as the library made it, in a block
    /// that is aligned for `pcre2_real_code`. The pattern and its tables
    /// stay alive and unchanged while the result is used.
    pub unsafe fn new(code: *const CodeBlock<U>) -> Self {
        Pattern {
            code,
            block: PhantomData,
        }
    }

    /// Where the table of names ends and where the code starts and ends in
    /// the block of a header, in code units.
    #[inline]
    fn parts(header: &Header) -> (usize, usize, usize) {
        let unit = size_of::<U>();
        let names = usize::from(header.name_count) * usize::from(header.name_entry_size);
        (
            size_of::<CodeBlock<U>>() / unit + names,
            header.code_start as usize / unit,
            header.blocksize as usize / unit,
        )
    }

    /// The address of the block, `pcre2_code *`.
    pub fn block(self) -> *const CodeBlock<U> {
        self.code
    }

    /// The address that the library tells the pattern by.
    #[inline]
    pub fn id(self) -> usize {
        self.real_code().id()
    }
}

impl<U: CodeUnit> Compiled<U> for Pattern<'_, U> {
    #[inline]
    fn real_code(&self) -> RealCode<'_, U> {
        // SAFETY: `new` got a live pattern in an aligned block.
        let block = unsafe { &*self.code };
        let header = &block.header;
        let (names_end, code_start, code_end) = Self::parts(header);
        let start = size_of::<CodeBlock<U>>() / size_of::<U>();
        let units = self.code.cast::<U>();
        // SAFETY: `new` got a block of the library, which has the parts
        // in this order up to the size in its header, and its tables.
        // Lengths that could not be ones of such a block count as zero.
        unsafe {
            RealCode {
                header,
                tables: &*block.tables.cast::<[u8; TABLES_LENGTH]>(),
                name_table: std::slice::from_raw_parts(units.add(start), names_end - start),
                char_lists: std::slice::from_raw_parts(
                    units.add(names_end),
                    code_start.saturating_sub(names_end),
                ),
                code: std::slice::from_raw_parts(
                    units.add(code_start),
                    code_end.saturating_sub(code_start),
                ),
            }
        }
    }
}

/// The pattern of a pointer of the caller, after the checks of the
/// original for null, for the magic number and for the width.
///
/// # Safety
///
/// `code` is null or a live pattern of some width, which stays alive and
/// unchanged while the result is used.
pub unsafe fn code_ref<'a, U: CodeUnit>(
    code: *const CodeBlock<U>,
) -> Result<Pattern<'a, U>, c_int> {
    if code.is_null() {
        return Err(PCRE2_ERROR_NULL);
    }
    // SAFETY: the two words lie at the same place in a pattern of every
    // width. A block that is no pattern may lie anywhere.
    let (magic_number, flags) = unsafe {
        (
            (&raw const (*code).header.magic_number).read_unaligned(),
            (&raw const (*code).header.flags).read_unaligned(),
        )
    };
    if magic_number != MAGIC_NUMBER {
        return Err(PCRE2_ERROR_BADMAGIC);
    }
    if flags & (U::WIDTH / 8) == 0 {
        return Err(PCRE2_ERROR_BADMODE);
    }
    // A block of the library is aligned for its header. One that is not
    // has the magic number by chance.
    if !code.is_aligned() {
        return Err(PCRE2_ERROR_BADMAGIC);
    }
    // SAFETY: the pattern has this width.
    Ok(unsafe { Pattern::new(code) })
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
    // SAFETY: the caller promises a live context or null.
    let context = unsafe { ccontext.as_ref() };
    let memctl = context.map_or(Memctl::DEFAULT, |context| context.memctl);
    // The pattern points to the tables that the context has now, and the
    // caller keeps them alive for it, pcre2_compile.c, `re->tables`.
    let tables = context
        .map(|context| context.tables)
        .filter(|tables| !tables.is_null())
        .unwrap_or(DEFAULT_TABLES.as_ptr());
    // The compiler works with a copy of the context on the stack, so that
    // its guard may change the context, and with a copy of the tables.
    let numbers = context.map_or_else(
        pcre2_oxide::raw::CompileContext::new,
        CompileContext::numbers,
    );
    let guard = context.and_then(CompileContext::guard);
    // SAFETY: the caller promises the tables of the context.
    let copy = unsafe { tables.cast::<[u8; TABLES_LENGTH]>().read_unaligned() };
    let parts = CompileParts {
        tables: &copy,
        stack_guard: guard.as_ref().map(|guard| guard as &GuardFn),
    };
    let (header, block) = match compile_parts(pattern, options, &numbers, parts, &memctl) {
        Ok(parts) => parts,
        Err(error) => {
            *errorcode = error.code;
            *erroroffset = error.offset;
            return ptr::null_mut();
        }
    };
    let code = block.into_raw().cast::<CodeBlock<U>>();
    if !code.is_aligned() {
        // SAFETY: the block came from these functions.
        unsafe { memctl.give_back(code.cast()) };
        *errorcode = COMPILE_ERROR_BASE + 21;
        return ptr::null_mut();
    }
    // SAFETY: the library left the room of `pcre2_real_code` at the start
    // of the block, which is aligned for it. The padding at its end is set
    // after the header, which may leave it undefined.
    unsafe {
        code.write(CodeBlock {
            memctl,
            tables,
            executable_jit: ptr::null_mut(),
            unused: [0; UNUSED],
            header,
            units: PhantomData,
        });
        code.cast::<u8>()
            .add(size_of::<CodeBlock<U>>() - PADDING)
            .write_bytes(0xcd, PADDING);
    }
    code
}

/// `pcre2_code_copy()` and `pcre2_code_copy_with_tables()`. The copy is a
/// block of the memory functions of the pattern. It shares the tables of
/// the pattern, or gets a copy of them in a block of its own.
///
/// # Safety
///
/// `code` is null or a live pattern.
pub unsafe fn code_copy<U: CodeUnit>(
    code: *const CodeBlock<U>,
    with_tables: bool,
) -> *mut CodeBlock<U> {
    if code.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: the caller promises a live pattern, whose block has the size
    // in its header. The copies are blocks of that size and of the size of
    // the tables with their count.
    unsafe {
        let memctl = (*code).memctl;
        let blocksize = (*code).header.blocksize as usize;
        let copy = memctl.request(blocksize).cast::<CodeBlock<U>>();
        if copy.is_null() {
            return copy;
        }
        if !copy.is_aligned() {
            memctl.give_back(copy.cast());
            return ptr::null_mut();
        }
        ptr::copy_nonoverlapping(code.cast::<u8>(), copy.cast::<u8>(), blocksize);
        (*copy).executable_jit = ptr::null_mut();
        if with_tables {
            let tables = memctl.request(TABLES_BLOCK_SIZE);
            if tables.is_null() {
                memctl.give_back(copy.cast());
                return ptr::null_mut();
            }
            ptr::copy_nonoverlapping((*code).tables, tables, TABLES_LENGTH);
            tables.add(TABLES_LENGTH).cast::<usize>().write_unaligned(1);
            (*copy).tables = tables;
            (*copy).header.flags |= PCRE2_DEREF_TABLES;
        } else if (*code).header.flags & PCRE2_DEREF_TABLES != 0 {
            // The tables of a deserialized pattern count their patterns.
            let count = (*code).tables.cast_mut().add(TABLES_LENGTH).cast::<usize>();
            count.write_unaligned(count.read_unaligned().wrapping_add(1));
        }
        copy
    }
}

/// `pcre2_code_free()`. The tables of a pattern with `PCRE2_DEREF_TABLES`
/// go back with the last pattern that uses them, before its block.
///
/// # Safety
///
/// `code` is null or a live pattern, which is not used afterwards.
pub unsafe fn code_free<U: CodeUnit>(code: *mut CodeBlock<U>) {
    if code.is_null() {
        return;
    }
    // SAFETY: the caller promises a live pattern. Its tables with the flag
    // are a block of its memory functions with their count after them.
    unsafe {
        let memctl = (*code).memctl;
        if (*code).header.flags & PCRE2_DEREF_TABLES != 0 {
            let tables = (*code).tables.cast_mut();
            let count = tables.add(TABLES_LENGTH).cast::<usize>();
            let references = count.read_unaligned();
            if references > 0 {
                count.write_unaligned(references - 1);
                if references == 1 {
                    memctl.give_back(tables);
                }
            }
        }
        memctl.give_back(code.cast());
    }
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
        return info_size(what).map_or(PCRE2_ERROR_BADOPTION, |size| size as c_int);
    }
    // SAFETY: the caller promises a live pattern.
    let code = match unsafe { code_ref(code) } {
        Ok(code) => code,
        Err(error) => return error,
    };
    let info = match pattern_info(&code, what) {
        Ok(info) => info,
        Err(error) => return error,
    };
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
    let Some(callback) = callback else {
        return PCRE2_ERROR_NULL;
    };
    // SAFETY: the caller promises a live pattern.
    let code = match unsafe { code_ref(code) } {
        Ok(code) => code,
        Err(error) => return error,
    };
    let pattern_code = code.real_code().code;
    callout_enumerate(&code, |block| {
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
    use pcre2_oxide::raw::compile;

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
