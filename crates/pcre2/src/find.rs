//! The search for a code unit in either of two cases, which the start of a
//! match uses for its first code unit and for the code unit that a match
//! requires. The original calls `memchr()` there. Bytes are compared a
//! block at a time, wider code units one by one.

use crate::code_unit::CodeUnit;

/// The first place of `a` or `b` in the units.
#[inline]
pub(crate) fn find_unit<U: CodeUnit>(units: &[U], a: u32, b: u32) -> Option<usize> {
    match (U::as_bytes(units), u8::try_from(a), u8::try_from(b)) {
        (Some(bytes), Ok(a), Ok(b)) => find_byte(bytes, a, b),
        _ => units.iter().position(|&unit| {
            let unit = unit.to_u32();
            unit == a || unit == b
        }),
    }
}

/// The first place of `a` or `b` in the whole blocks of `N` bytes at the
/// start of the bytes, or else the count of the bytes in those blocks. A
/// block gives a word with a bit for each of its bytes that is one of the
/// two, which the compiler makes with vector compares.
#[inline(always)]
fn find_in_blocks<const N: usize>(bytes: &[u8], a: u8, b: u8) -> Result<usize, usize> {
    let mut offset = 0;
    for block in bytes.as_chunks::<N>().0 {
        let mut hits = 0u32;
        for (bit, &byte) in block.iter().enumerate() {
            hits |= u32::from(byte == a || byte == b) << bit;
        }
        if hits != 0 {
            return Ok(offset + hits.trailing_zeros() as usize);
        }
        offset += N;
    }
    Err(offset)
}

/// The first place of `a` or `b` in the bytes. Blocks of 32 bytes are
/// passed first, then what is left of them in smaller blocks and at last
/// byte by byte.
fn find_byte(bytes: &[u8], a: u8, b: u8) -> Option<usize> {
    let mut offset = match find_in_blocks::<32>(bytes, a, b) {
        Ok(found) => return Some(found),
        Err(passed) => passed,
    };
    match find_in_blocks::<16>(&bytes[offset..], a, b) {
        Ok(found) => return Some(offset + found),
        Err(passed) => offset += passed,
    }
    match find_in_blocks::<8>(&bytes[offset..], a, b) {
        Ok(found) => return Some(offset + found),
        Err(passed) => offset += passed,
    }
    bytes[offset..]
        .iter()
        .position(|&byte| byte == a || byte == b)
        .map(|found| offset + found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_first_of_two_units_anywhere() {
        let text: Vec<u8> = (0..100u8).map(|i| b'a' + i % 20).collect();
        for (a, b) in [
            (b'z', b'z'),
            (b'c', b'c'),
            (b'k', b'e'),
            (b'Q', b's'),
            (0, 0xff),
        ] {
            for start in 0..20 {
                let expected = text[start..].iter().position(|&c| c == a || c == b);
                assert_eq!(find_unit(&text[start..], a.into(), b.into()), expected);
            }
        }
        // One unit at each place of texts of each length, so that every
        // size of block and the bytes after the blocks find it, and a
        // second unit after it does not count.
        for length in 0..100 {
            for place in 0..length {
                let mut text = vec![b'.'; length];
                text[place] = b'x';
                if place + 1 < length {
                    text[place + 1] = b'y';
                }
                assert_eq!(find_unit(&text, u32::from(b'x'), 0), Some(place));
                assert_eq!(find_unit(&text, 0, u32::from(b'x')), Some(place));
                assert_eq!(
                    find_unit(&text, u32::from(b'y'), u32::from(b'x')),
                    Some(place)
                );
            }
            assert_eq!(find_unit(&vec![b'.'; length], u32::from(b'x'), 0), None);
        }
        let wide: Vec<u16> = vec![1, 2, 0x100, 3];
        assert_eq!(find_unit(&wide, 0x100, 0x100), Some(2));
        assert_eq!(find_unit(&wide, 7, 3), Some(3));
    }
}
