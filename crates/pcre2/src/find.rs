//! The search for a code unit in either of two cases, which the start of a
//! match uses for its first code unit and for the code unit that a match
//! requires. The original calls `memchr()` there. Bytes are compared eight
//! at a time in a word, wider code units one by one.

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

/// The first place of `a` or `b` in the bytes. Blocks without either are
/// passed first, in a loop without a way out, which the compiler turns
/// into vector compares. The place in the block that has one is then found
/// eight bytes at a time in a word.
fn find_byte(bytes: &[u8], a: u8, b: u8) -> Option<usize> {
    const BLOCK: usize = 32;
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGHS: u64 = 0x8080_8080_8080_8080;
    let mut offset = 0;
    for block in bytes.as_chunks::<BLOCK>().0 {
        let mut found = 0u8;
        for &byte in block {
            found |= u8::from(byte == a) | u8::from(byte == b);
        }
        if found != 0 {
            break;
        }
        offset += BLOCK;
    }
    // The high bit of each byte of a word that is zero, and of no byte
    // before the first of them.
    let zeros = |word: u64| word.wrapping_sub(ONES) & !word & HIGHS;
    let (wide_a, wide_b) = (ONES * u64::from(a), ONES * u64::from(b));
    for &chunk in bytes[offset..].as_chunks::<8>().0 {
        let word = u64::from_le_bytes(chunk);
        let hits = zeros(word ^ wide_a) | zeros(word ^ wide_b);
        if hits != 0 {
            return Some(offset + (hits.trailing_zeros() / 8) as usize);
        }
        offset += 8;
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
        let wide: Vec<u16> = vec![1, 2, 0x100, 3];
        assert_eq!(find_unit(&wide, 0x100, 0x100), Some(2));
        assert_eq!(find_unit(&wide, 7, 3), Some(3));
    }
}
