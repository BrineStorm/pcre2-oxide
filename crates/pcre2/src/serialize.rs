//! Serialization of compiled patterns. After pcre2_serialize.c.
//!
//! The serialized form is the one of the original on a 64-bit machine with
//! the same byte order, so that the port and the original can read each
//! other's data. It starts with a header of the magic number, the version,
//! the configuration and the count of patterns. The character tables
//! follow, which all patterns share. Then each pattern follows as the block
//! of `pcre2_real_code`, which is its header with the fields that hold
//! pointers set to zero, its table of names, its lists of characters and
//! its code.
//!
//! The original checks a serialized pattern only for its magic number and
//! for limits on its names. The port checks also that the parts of a block
//! fit into it, so that bad data cannot make it read past the data.

use std::sync::Arc;

use crate::compile::{Code, RealCode};
use crate::config::{MAX_NAME_COUNT, MAX_NAME_SIZE};
use crate::consts::*;
use crate::internal::{IMM2_SIZE, MAGIC_NUMBER, PCRE2_DEREF_TABLES, TABLES_LENGTH};
use crate::tables::Tables;
use crate::{PCRE2_MAJOR, PCRE2_MINOR};

/// A small check against data that is no serialized patterns.
const SERIALIZED_DATA_MAGIC: u32 = 0x5052_3253;
/// Only data of the same version is read.
const SERIALIZED_DATA_VERSION: u32 = PCRE2_MAJOR | (PCRE2_MINOR << 16);
/// The size of a code unit, of a pointer and of `PCRE2_SIZE` in the
/// original, which the port takes as 1, 8 and 8.
const SERIALIZED_DATA_CONFIG: u32 = 1 | (8 << 8) | (8 << 16);
/// The size of `pcre2_serialized_data`.
const DATA_HEADER_SIZE: usize = 16;

/// The size of `pcre2_real_code` and the offsets of its fields. The
/// memory control, the tables and the JIT code, which are pointers, come
/// first and are written as zeros.
const CODE_HEADER_SIZE: usize = 152;
const START_BITMAP: usize = 40;
const BLOCKSIZE: usize = 72;
const CODE_START: usize = 80;
const MAGIC: usize = 88;
const OPTIONS: usize = 92;
const LIMITS: usize = 108;
const CODEUNITS: usize = 120;
const CONVENTIONS: usize = 128;
const OPTIMIZATION_FLAGS: usize = 144;

/// `pcre2_serialize_encode()`. Writes the patterns, which must share their
/// character tables, into one block of data.
pub fn serialize_encode(codes: &[&Code]) -> Result<Vec<u8>, i32> {
    let Some(first) = codes.first() else {
        return Err(PCRE2_ERROR_BADDATA);
    };
    let tables = &first.real_code().tables;
    if codes
        .iter()
        .any(|code| !std::ptr::eq(&**tables, &*code.real_code().tables))
    {
        return Err(PCRE2_ERROR_MIXEDTABLES);
    }
    let count = i32::try_from(codes.len()).map_err(|_| PCRE2_ERROR_BADDATA)?;

    let mut data = Vec::new();
    for value in [
        SERIALIZED_DATA_MAGIC,
        SERIALIZED_DATA_VERSION,
        SERIALIZED_DATA_CONFIG,
        count as u32,
    ] {
        data.extend_from_slice(&value.to_le_bytes());
    }
    data.extend_from_slice(&tables[..]);
    for code in codes {
        encode_code(code.real_code(), &mut data);
    }
    Ok(data)
}

/// Writes the block of one pattern.
fn encode_code(re: &RealCode, data: &mut Vec<u8>) {
    let code_start = CODE_HEADER_SIZE + re.name_table.len() + re.char_lists.len();
    let blocksize = code_start + re.code.len();
    let start = data.len();
    data.resize(start + CODE_HEADER_SIZE, 0);
    let header = &mut data[start..];

    header[START_BITMAP..START_BITMAP + 32].copy_from_slice(&re.start_bitmap);
    header[BLOCKSIZE..BLOCKSIZE + 8].copy_from_slice(&(blocksize as u64).to_le_bytes());
    header[CODE_START..CODE_START + 8].copy_from_slice(&(code_start as u64).to_le_bytes());
    let words = [
        MAGIC_NUMBER,
        re.compile_options,
        re.overall_options,
        re.extra_options,
        re.flags,
        re.limit_heap,
        re.limit_match,
        re.limit_depth,
        re.first_codeunit,
        re.last_codeunit,
    ];
    for (i, word) in words.iter().enumerate() {
        header[MAGIC + 4 * i..MAGIC + 4 * i + 4].copy_from_slice(&word.to_le_bytes());
    }
    let halves = [
        re.bsr_convention,
        re.newline_convention,
        re.max_lookbehind,
        re.minlength,
        re.top_bracket,
        re.top_backref,
        re.name_entry_size,
        re.name_count,
    ];
    for (i, half) in halves.iter().enumerate() {
        header[CONVENTIONS + 2 * i..CONVENTIONS + 2 * i + 2].copy_from_slice(&half.to_le_bytes());
    }
    header[OPTIMIZATION_FLAGS..OPTIMIZATION_FLAGS + 4]
        .copy_from_slice(&re.optimization_flags.to_le_bytes());

    data.extend_from_slice(&re.name_table);
    data.extend_from_slice(&re.char_lists);
    data.extend_from_slice(&re.code);
}

/// Reads the header of serialized data. Returns the count of patterns.
fn data_header(bytes: &[u8]) -> Result<i32, i32> {
    let word = |i: usize| {
        bytes
            .get(4 * i..4 * i + 4)
            .map(|word| u32::from_le_bytes(word.try_into().expect("four bytes")))
    };
    let (Some(magic), Some(version), Some(config), Some(count)) =
        (word(0), word(1), word(2), word(3))
    else {
        return Err(PCRE2_ERROR_BADSERIALIZEDDATA);
    };
    if magic != SERIALIZED_DATA_MAGIC {
        return Err(PCRE2_ERROR_BADMAGIC);
    }
    if version != SERIALIZED_DATA_VERSION || config != SERIALIZED_DATA_CONFIG {
        return Err(PCRE2_ERROR_BADMODE);
    }
    Ok(count as i32)
}

/// `pcre2_serialize_get_number_of_codes()`. The count of patterns in
/// serialized data, or a negative error code.
pub fn serialize_get_number_of_codes(bytes: &[u8]) -> i32 {
    data_header(bytes).unwrap_or_else(|error| error)
}

/// `pcre2_serialize_decode()`. Reads up to `number_of_codes` patterns
/// from serialized data. The patterns share one copy of the character
/// tables.
pub fn serialize_decode(bytes: &[u8], number_of_codes: usize) -> Result<Vec<Code>, i32> {
    if number_of_codes == 0 {
        return Err(PCRE2_ERROR_BADDATA);
    }
    // The checks of the header come in the order of the original.
    let count = match bytes.get(12..16) {
        Some(count) if i32::from_le_bytes(count.try_into().expect("four bytes")) <= 0 => {
            return Err(PCRE2_ERROR_BADSERIALIZEDDATA)
        }
        _ => data_header(bytes)?,
    };
    let count = number_of_codes.min(count as usize);

    let tables_end = DATA_HEADER_SIZE + TABLES_LENGTH;
    let Some(tables) = bytes.get(DATA_HEADER_SIZE..tables_end) else {
        return Err(PCRE2_ERROR_BADSERIALIZEDDATA);
    };
    let tables: Arc<[u8; TABLES_LENGTH]> =
        Arc::new(tables.try_into().expect("the length of the tables"));

    let mut codes = Vec::with_capacity(count);
    let mut src = tables_end;
    for _ in 0..count {
        let block = bytes.get(src..).unwrap_or_default();
        let (re, blocksize) = decode_code(block, Tables::Shared(Arc::clone(&tables)))?;
        codes.push(Code::from_real_code(re));
        src += blocksize;
    }
    Ok(codes)
}

/// Reads the block of one pattern at the start of `block`. Returns the
/// pattern and the size of its block.
fn decode_code(block: &[u8], tables: Tables) -> Result<(RealCode, usize), i32> {
    const BAD: i32 = PCRE2_ERROR_BADSERIALIZEDDATA;
    let size = |at: usize| {
        block
            .get(at..at + 8)
            .map(|size| u64::from_le_bytes(size.try_into().expect("eight bytes")))
            .and_then(|size| usize::try_from(size).ok())
    };
    let blocksize = size(BLOCKSIZE).ok_or(BAD)?;
    if blocksize <= CODE_HEADER_SIZE || blocksize > block.len() {
        return Err(BAD);
    }
    let block = &block[..blocksize];
    let word = |at: usize| u32::from_le_bytes(block[at..at + 4].try_into().expect("four bytes"));
    let half = |at: usize| u16::from_le_bytes(block[at..at + 2].try_into().expect("two bytes"));

    let name_entry_size = half(CONVENTIONS + 12);
    let name_count = half(CONVENTIONS + 14);
    if word(MAGIC) != MAGIC_NUMBER
        || usize::from(name_entry_size) > MAX_NAME_SIZE + IMM2_SIZE + 1
        || usize::from(name_count) > MAX_NAME_COUNT
    {
        return Err(BAD);
    }
    // The table of names must fit before the code, which must have room
    // for its end.
    let code_start = size(CODE_START).ok_or(BAD)?;
    let names = usize::from(name_entry_size) * usize::from(name_count);
    if code_start < CODE_HEADER_SIZE + names || code_start >= blocksize {
        return Err(BAD);
    }

    let re = RealCode {
        tables,
        start_bitmap: block[START_BITMAP..START_BITMAP + 32]
            .try_into()
            .expect("a bitmap of 32 bytes"),
        compile_options: word(OPTIONS),
        overall_options: word(OPTIONS + 4),
        extra_options: word(OPTIONS + 8),
        flags: word(OPTIONS + 12) | PCRE2_DEREF_TABLES,
        limit_heap: word(LIMITS),
        limit_match: word(LIMITS + 4),
        limit_depth: word(LIMITS + 8),
        first_codeunit: word(CODEUNITS),
        last_codeunit: word(CODEUNITS + 4),
        bsr_convention: half(CONVENTIONS),
        newline_convention: half(CONVENTIONS + 2),
        max_lookbehind: half(CONVENTIONS + 4),
        minlength: half(CONVENTIONS + 6),
        top_bracket: half(CONVENTIONS + 8),
        top_backref: half(CONVENTIONS + 10),
        name_entry_size,
        name_count,
        optimization_flags: word(OPTIMIZATION_FLAGS),
        name_table: block[CODE_HEADER_SIZE..CODE_HEADER_SIZE + names].to_vec(),
        char_lists: block[CODE_HEADER_SIZE + names..code_start].to_vec(),
        code: block[code_start..].to_vec(),
    };
    Ok((re, blocksize))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::CompileContext;
    use crate::{match_pattern, MatchData};

    fn pattern(text: &[u8]) -> Code {
        crate::compile(text, 0, None).expect("a valid pattern")
    }

    #[test]
    fn patterns_come_back_from_their_data() {
        let first = pattern(b"(?<word>[a-z]+)\\s+(\\d+)");
        let second = pattern(b"(*MARK:A)x|y");
        let data = serialize_encode(&[&first, &second]).expect("data");
        assert_eq!(serialize_get_number_of_codes(&data), 2);

        let codes = serialize_decode(&data, 5).expect("patterns");
        assert_eq!(codes.len(), 2);
        let re = codes[0].real_code();
        assert_eq!(re.code, first.real_code().code);
        assert_eq!(re.name_table, first.real_code().name_table);
        assert_eq!(re.name_count, 1);
        assert_ne!(re.flags & PCRE2_DEREF_TABLES, 0);

        let mut data_block = MatchData::from_pattern(&codes[0]);
        let rc = match_pattern(&codes[0], b"metcalfe 33", 0, 0, &mut data_block, None);
        assert_eq!(rc, 3);
        assert_eq!(data_block.ovector()[..6], [0, 11, 0, 8, 9, 11]);

        // A smaller count reads only the first patterns.
        assert_eq!(serialize_decode(&data, 1).expect("a pattern").len(), 1);
    }

    #[test]
    fn data_has_the_layout_of_the_original() {
        let data = serialize_encode(&[&pattern(b"abc")]).expect("data");
        assert_eq!(data[..4], 0x5052_3253u32.to_le_bytes());
        assert_eq!(data[4..8], (10u32 | (49 << 16)).to_le_bytes());
        assert_eq!(data[8..12], 0x0008_0801u32.to_le_bytes());
        assert_eq!(data[12..16], 1u32.to_le_bytes());
        assert_eq!(data[16..16 + TABLES_LENGTH], crate::tables::DEFAULT_TABLES);
        let block = &data[16 + TABLES_LENGTH..];
        // The pointers are zero.
        assert!(block[..START_BITMAP].iter().all(|&byte| byte == 0));
        assert_eq!(block[MAGIC..MAGIC + 4], MAGIC_NUMBER.to_le_bytes());
        assert_eq!(
            block.len(),
            u64::from_le_bytes(block[72..80].try_into().unwrap()) as usize
        );
    }

    #[test]
    fn patterns_with_other_tables_are_refused() {
        let mut context = CompileContext::new();
        context.set_character_tables(Some(Tables::Shared(Arc::new(crate::maketables()))));
        let other = crate::compile(b"abc", 0, Some(&context)).expect("a valid pattern");
        assert_eq!(
            serialize_encode(&[&pattern(b"x"), &other]).err(),
            Some(PCRE2_ERROR_MIXEDTABLES)
        );
        assert_eq!(serialize_encode(&[]).err(), Some(PCRE2_ERROR_BADDATA));
    }

    #[test]
    fn bad_data_is_refused() {
        let data = serialize_encode(&[&pattern(b"abc")]).expect("data");
        assert_eq!(serialize_decode(&data, 0).err(), Some(PCRE2_ERROR_BADDATA));
        assert_eq!(
            serialize_get_number_of_codes(&data[..3]),
            PCRE2_ERROR_BADSERIALIZEDDATA
        );

        let mut bad = data.clone();
        bad[0] ^= 1;
        assert_eq!(serialize_decode(&bad, 1).err(), Some(PCRE2_ERROR_BADMAGIC));
        let mut bad = data.clone();
        bad[4] ^= 1;
        assert_eq!(serialize_decode(&bad, 1).err(), Some(PCRE2_ERROR_BADMODE));
        let mut bad = data.clone();
        bad[12..16].copy_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            serialize_decode(&bad, 1).err(),
            Some(PCRE2_ERROR_BADSERIALIZEDDATA)
        );

        // Every cut and every changed byte of a block is refused or read
        // without a panic.
        let block = 16 + TABLES_LENGTH;
        for end in 0..data.len() {
            let _ = serialize_decode(&data[..end], 1);
        }
        for at in block..data.len() {
            let mut bad = data.clone();
            bad[at] = 0xff;
            let _ = serialize_decode(&bad, 1);
        }
        // A block that claims more than the data has is refused.
        let mut bad = data.clone();
        bad[block + BLOCKSIZE] += 1;
        assert_eq!(
            serialize_decode(&bad, 1).err(),
            Some(PCRE2_ERROR_BADSERIALIZEDDATA)
        );
    }
}
