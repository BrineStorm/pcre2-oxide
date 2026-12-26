//! Serialized patterns. After pcre2_serialize.c.
//!
//! A pattern is a block in the layout of the original, so the data has a
//! copy of each block, and a decoded pattern is a copy of its block in the
//! data, in the byte order of the machine as in the original. Only the maps
//! and the lists of classes are little-endian everywhere. The original
//! trusts the code of the data. The port checks it with the library before a
//! matcher sees it.

use std::ffi::c_int;
use std::mem::{offset_of, size_of};
use std::ptr;

use pcre2_oxide::raw::code_check::{self, CodeError};
use pcre2_oxide::raw::internal::{
    decoded_header_fits, serialized_data_count, serialized_data_header, Header, MAGIC_NUMBER,
    PCRE2_DEREF_TABLES, TABLES_LENGTH,
};
use pcre2_oxide::raw::{
    serialize_get_number_of_codes, CodeUnit, Compiled, PCRE2_ERROR_BADDATA, PCRE2_ERROR_BADMAGIC,
    PCRE2_ERROR_BADMODE, PCRE2_ERROR_BADSERIALIZEDDATA, PCRE2_ERROR_MIXEDTABLES,
    PCRE2_ERROR_NOMEMORY, PCRE2_ERROR_NULL,
};

use crate::compile::{CodeBlock, Pattern, TABLES_BLOCK_SIZE};
use crate::context::{memctl_from, GeneralContext};
use crate::memctl::{self, Memctl};

/// The size of `pcre2_serialized_data`, the header of serialized data.
const DATA_HEADER_SIZE: usize = 16;

/// The start of a block of a pattern that the data has as zeros, which are
/// the memory functions, the tables and the JIT code of `pcre2_real_code`.
const POINTERS_SIZE: usize = offset_of!(CodeBlock<u8>, header);

/// The offset of the size of a pattern in its block.
const BLOCKSIZE_OFFSET: usize = POINTERS_SIZE + offset_of!(Header, blocksize);

/// The header of serialized data in the byte order of the machine from the
/// little-endian one of the library, and back.
fn native(mut header: [u8; DATA_HEADER_SIZE]) -> [u8; DATA_HEADER_SIZE] {
    for word in header.as_chunks_mut::<4>().0 {
        *word = u32::from_le_bytes(*word).to_ne_bytes();
    }
    header
}

/// The header of the library from the start of serialized data.
///
/// # Safety
///
/// `bytes` points to a header of serialized data.
unsafe fn header_of(bytes: *const u8) -> [u8; DATA_HEADER_SIZE] {
    // SAFETY: the caller promises a header, and bytes have no alignment.
    native(unsafe { bytes.cast::<[u8; DATA_HEADER_SIZE]>().read() })
}

/// `pcre2_serialize_encode()`. The data comes in memory of the general
/// context, and the caller frees it with `pcre2_serialize_free()`.
///
/// # Safety
///
/// `codes` has `number_of_codes` pointers to patterns, and the other
/// pointers are null or valid.
pub unsafe fn encode<U: CodeUnit>(
    codes: *const *const CodeBlock<U>,
    number_of_codes: i32,
    serialized_bytes: *mut *mut u8,
    serialized_size: *mut usize,
    gcontext: *const GeneralContext,
) -> i32 {
    // An error leaves no data, even for a caller that ignores the code.
    // SAFETY: the caller promises valid pointers unless they are null.
    unsafe {
        if !serialized_bytes.is_null() {
            serialized_bytes.write(ptr::null_mut());
        }
        if !serialized_size.is_null() {
            serialized_size.write(0);
        }
    }
    if codes.is_null() || serialized_bytes.is_null() || serialized_size.is_null() {
        return PCRE2_ERROR_NULL;
    }
    if number_of_codes <= 0 {
        return PCRE2_ERROR_BADDATA;
    }
    let count = number_of_codes as usize;

    // The size of the data. The patterns must share their tables.
    let mut total_size = DATA_HEADER_SIZE + TABLES_LENGTH;
    let mut tables: *const u8 = ptr::null();
    for i in 0..count {
        // SAFETY: the caller promises the pointers to the patterns, which
        // are null or live. The magic number is read as in `code_ref`.
        let (code, magic_number) = unsafe {
            let code = codes.add(i).read();
            if code.is_null() {
                return PCRE2_ERROR_NULL;
            }
            let magic_number = (&raw const (*code).header.magic_number).read_unaligned();
            (code, magic_number)
        };
        if magic_number != MAGIC_NUMBER {
            return PCRE2_ERROR_BADMAGIC;
        }
        // SAFETY: the block is a pattern of some width.
        let (flags, pattern_tables, blocksize) = unsafe {
            (
                (&raw const (*code).header.flags).read_unaligned(),
                (&raw const (*code).tables).read_unaligned(),
                (&raw const (*code).header.blocksize).read_unaligned(),
            )
        };
        // The original writes a pattern of another width into the data,
        // which then decodes into a pattern that nothing accepts, see
        // https://github.com/PCRE2Project/pcre2/pull/1211.
        if flags & (U::WIDTH / 8) == 0 {
            return PCRE2_ERROR_BADMODE;
        }
        if tables.is_null() {
            tables = pattern_tables;
        } else if tables != pattern_tables {
            return PCRE2_ERROR_MIXEDTABLES;
        }
        total_size = match usize::try_from(blocksize)
            .ok()
            .and_then(|blocksize| total_size.checked_add(blocksize))
        {
            Some(size) => size,
            None => return PCRE2_ERROR_NOMEMORY,
        };
    }

    // SAFETY: the caller promises a live context.
    let bytes = memctl::new_with_memctl(&unsafe { memctl_from(gcontext) }, total_size);
    if bytes.is_null() {
        return PCRE2_ERROR_NOMEMORY;
    }
    // SAFETY: the block has room for the header, the tables and the blocks
    // of the patterns, which were counted above, and the caller promises
    // the patterns with their tables and the two places for the result.
    unsafe {
        let header = native(serialized_data_header::<U>(number_of_codes));
        ptr::copy_nonoverlapping(header.as_ptr(), bytes, DATA_HEADER_SIZE);
        let mut dst = bytes.add(DATA_HEADER_SIZE);
        ptr::copy_nonoverlapping(tables, dst, TABLES_LENGTH);
        dst = dst.add(TABLES_LENGTH);
        for i in 0..count {
            let code = codes.add(i).read();
            let blocksize = (&raw const (*code).header.blocksize).read_unaligned() as usize;
            ptr::copy_nonoverlapping(code.cast::<u8>(), dst, blocksize);
            // The pointers are set again when the data is decoded. They
            // are zero in the data, so that the data of a pattern is always
            // the same.
            dst.write_bytes(0, POINTERS_SIZE);
            dst = dst.add(blocksize);
        }
        serialized_bytes.write(bytes);
        serialized_size.write(total_size);
    }
    number_of_codes
}

/// Reads the pattern at the start of `src` into a block of the functions
/// of `memctl`, with the tables of the data. Gives the block and its size.
///
/// # Safety
///
/// `src` points to the block of a pattern in serialized data, and `tables`
/// to a block of tables that stays alive with the pattern.
unsafe fn decode_code<U: CodeUnit>(
    src: *const u8,
    tables: *const u8,
    memctl: &Memctl,
) -> Result<(*mut CodeBlock<U>, usize), c_int> {
    // The data may lie anywhere, so the size is read byte by byte.
    // SAFETY: the caller promises the start of a block.
    let blocksize = unsafe { src.add(BLOCKSIZE_OFFSET).cast::<u64>().read_unaligned() };
    let blocksize = usize::try_from(blocksize).unwrap_or(0);
    if blocksize <= size_of::<CodeBlock<U>>() {
        return Err(PCRE2_ERROR_BADSERIALIZEDDATA);
    }
    let code = memctl.request(blocksize).cast::<CodeBlock<U>>();
    if code.is_null() {
        return Err(PCRE2_ERROR_NOMEMORY);
    }
    // SAFETY: the new block has the size of the block in the data, which
    // the caller promises. The pattern gets the memory functions of the
    // call in place of the zeros of the data.
    let checked = unsafe {
        if !code.is_aligned() {
            memctl.give_back(code.cast());
            return Err(PCRE2_ERROR_NOMEMORY);
        }
        ptr::copy_nonoverlapping(
            src.add(size_of::<Memctl>()),
            code.cast::<u8>().add(size_of::<Memctl>()),
            blocksize - size_of::<Memctl>(),
        );
        (*code).memctl = *memctl;
        if decoded_header_fits::<U>(&(*code).header) {
            (*code).tables = tables;
            (*code).executable_jit = ptr::null_mut();
            (*code).header.flags |= PCRE2_DEREF_TABLES;
            // The check of the code takes the memory for its lists beyond
            // the stack from the system, as the original has no such
            // request to the caller.
            let pattern = Pattern::new(code);
            code_check::check_in(pattern.real_code(), &Memctl::DEFAULT)
        } else {
            Err(CodeError::Damaged("header", 0))
        }
    };
    match checked {
        Ok(()) => Ok((code, blocksize)),
        Err(error) => {
            // SAFETY: the block came from these functions.
            unsafe { memctl.give_back(code.cast()) };
            Err(match error {
                CodeError::Damaged(..) => PCRE2_ERROR_BADSERIALIZEDDATA,
                CodeError::NoMemory => PCRE2_ERROR_NOMEMORY,
            })
        }
    }
}

/// `pcre2_serialize_decode()`. The patterns get the memory functions of
/// the general context. They share one block of tables, which has the
/// count of the patterns after the tables and goes back with the last of
/// them.
///
/// # Safety
///
/// `codes` has room for `number_of_codes` pointers, `bytes` points to
/// serialized data, and `gcontext` is null or a live context.
pub unsafe fn decode<U: CodeUnit>(
    codes: *mut *mut CodeBlock<U>,
    number_of_codes: i32,
    bytes: *const u8,
    gcontext: *const GeneralContext,
) -> i32 {
    if bytes.is_null() || codes.is_null() {
        return PCRE2_ERROR_NULL;
    }
    if number_of_codes <= 0 {
        return PCRE2_ERROR_BADDATA;
    }
    // SAFETY: the caller promises a header and a live context.
    let (header, memctl) = unsafe { (header_of(bytes), memctl_from(gcontext)) };
    let number_of_codes = match serialized_data_count::<U>(&header) {
        Ok(count) => number_of_codes.min(count),
        Err(error) => return error,
    };

    // The tables come first, with the count of their patterns after them.
    let tables = memctl.request(TABLES_BLOCK_SIZE);
    if tables.is_null() {
        return PCRE2_ERROR_NOMEMORY;
    }
    // SAFETY: the caller promises the tables and the blocks that the header
    // counts in the data, and the room for the pointers. Each block is
    // checked before the next one is read.
    unsafe {
        let mut src = bytes.add(DATA_HEADER_SIZE);
        ptr::copy_nonoverlapping(src, tables, TABLES_LENGTH);
        tables
            .add(TABLES_LENGTH)
            .cast::<usize>()
            .write_unaligned(number_of_codes as usize);
        src = src.add(TABLES_LENGTH);
        for i in 0..number_of_codes as usize {
            match decode_code::<U>(src, tables, &memctl) {
                Ok((code, blocksize)) => {
                    codes.add(i).write(code);
                    src = src.add(blocksize);
                }
                Err(error) => {
                    // The tables go back before the patterns that were
                    // made, as in the original.
                    memctl.give_back(tables);
                    for j in 0..i {
                        memctl.give_back(codes.add(j).read().cast());
                        codes.add(j).write(ptr::null_mut());
                    }
                    return error;
                }
            }
        }
    }
    number_of_codes
}

/// `pcre2_serialize_get_number_of_codes()`.
///
/// # Safety
///
/// `bytes` is null or points to a header of serialized data.
pub unsafe fn number_of_codes<U: CodeUnit>(bytes: *const u8) -> c_int {
    if bytes.is_null() {
        return PCRE2_ERROR_NULL;
    }
    // SAFETY: the caller promises a header.
    serialize_get_number_of_codes::<U>(&unsafe { header_of(bytes) })
}
