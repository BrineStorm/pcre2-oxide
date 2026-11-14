//! Serialized patterns. After the checks of the arguments in
//! pcre2_serialize.c.

use std::ffi::c_int;
use std::ptr;
use std::sync::Arc;

use pcre2_rs::internal::TABLES_LENGTH;
use pcre2_rs::{
    serialize_decode, serialize_encode, serialize_get_number_of_codes, Code, CodeUnit,
    PCRE2_ERROR_BADDATA, PCRE2_ERROR_NOMEMORY, PCRE2_ERROR_NULL,
};

use crate::allocator::with_memctl_checked;
use crate::compile::{code_ref, CodeBlock, SharedTables};
use crate::context::{memctl_from, GeneralContext};
use crate::memctl;

/// The size of `pcre2_serialized_data`, the header of serialized data.
const DATA_HEADER_SIZE: usize = 16;
/// The offset of the size of a pattern in its block.
const BLOCKSIZE_OFFSET: usize = 72;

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
    if codes.is_null() || serialized_bytes.is_null() || serialized_size.is_null() {
        return PCRE2_ERROR_NULL;
    }
    if number_of_codes <= 0 {
        return PCRE2_ERROR_BADDATA;
    }
    let mut patterns: Vec<&Code<U>> = Vec::new();
    for i in 0..number_of_codes as usize {
        // SAFETY: the caller promises the pointers to the patterns.
        match unsafe { code_ref(codes.add(i).read()) } {
            Ok(code) => patterns.push(code),
            Err(error) => return error,
        }
    }
    let data = match serialize_encode(&patterns) {
        Ok(data) => data,
        Err(error) => return error,
    };
    // SAFETY: the caller promises a live context.
    let block = memctl::new_with_memctl(&unsafe { memctl_from(gcontext) }, data.len());
    if block.is_null() {
        return PCRE2_ERROR_NOMEMORY;
    }
    // SAFETY: the block has room for the data, and the caller promises
    // the pointers.
    unsafe {
        ptr::copy_nonoverlapping(data.as_ptr(), block, data.len());
        serialized_bytes.write(block);
        serialized_size.write(data.len());
    }
    number_of_codes
}

/// The serialized data up to the end of the patterns that a decode reads.
/// The original reads the data without its length. Data with a bad header
/// is cut after the header, where the library finds the error.
///
/// # Safety
///
/// `bytes` points to serialized data with a valid header, or to at least a
/// header.
unsafe fn serialized_data<'a, U: CodeUnit>(bytes: *const u8, number_of_codes: usize) -> &'a [u8] {
    // SAFETY: the caller promises a header.
    let header = unsafe { std::slice::from_raw_parts(bytes, DATA_HEADER_SIZE) };
    let count = serialize_get_number_of_codes::<U>(header);
    if count <= 0 {
        return header;
    }
    let mut length = DATA_HEADER_SIZE + TABLES_LENGTH;
    for _ in 0..number_of_codes.min(count as usize) {
        // SAFETY: the caller promises the blocks that the header counts.
        let size = unsafe {
            bytes
                .add(length + BLOCKSIZE_OFFSET)
                .cast::<[u8; 8]>()
                .read_unaligned()
        };
        // A size that cannot be a block ends the data there, where the
        // library finds it damaged.
        let size = u64::from_le_bytes(size);
        match usize::try_from(size)
            .ok()
            .filter(|&size| size > BLOCKSIZE_OFFSET + 8)
            .and_then(|size| length.checked_add(size))
        {
            Some(end) => length = end,
            None => {
                length += BLOCKSIZE_OFFSET + 8;
                break;
            }
        }
    }
    // SAFETY: as above.
    unsafe { std::slice::from_raw_parts(bytes, length) }
}

/// `pcre2_serialize_decode()`. The patterns get the memory functions of
/// the general context.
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
    // SAFETY: the caller promises the data and a live context.
    let (data, memctl) = unsafe {
        (
            serialized_data::<U>(bytes, number_of_codes as usize),
            memctl_from(gcontext),
        )
    };
    // The patterns are made with the memory functions of the context.
    let (decoded, no_memory) = with_memctl_checked(memctl, || {
        serialize_decode::<U>(data, number_of_codes as usize)
    });
    if no_memory {
        return PCRE2_ERROR_NOMEMORY;
    }
    let patterns = match decoded {
        Ok(patterns) => patterns,
        Err(error) => return error,
    };
    // The tables come first, as in the original, in one block that the
    // patterns share.
    let tables = data
        .get(DATA_HEADER_SIZE..DATA_HEADER_SIZE + TABLES_LENGTH)
        .unwrap_or_default();
    let Some(tables) = SharedTables::new(&memctl, tables) else {
        return PCRE2_ERROR_NOMEMORY;
    };
    let tables = Arc::new(tables);
    let count = patterns.len();
    for (i, pattern) in patterns.into_iter().enumerate() {
        let block = memctl::new_object(&memctl, || {
            CodeBlock::with_tables(pattern, Some(Arc::clone(&tables)))
        });
        if block.is_null() {
            for j in 0..i {
                // SAFETY: the patterns before were made here.
                unsafe {
                    memctl::free_object(codes.add(j).read());
                    codes.add(j).write(std::ptr::null_mut());
                }
            }
            return PCRE2_ERROR_NOMEMORY;
        }
        // SAFETY: the caller promises the room.
        unsafe { codes.add(i).write(block) };
    }
    count as i32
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
    serialize_get_number_of_codes::<U>(unsafe {
        std::slice::from_raw_parts(bytes, DATA_HEADER_SIZE)
    })
}
