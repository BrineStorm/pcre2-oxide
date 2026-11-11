//! Reading of characters from a string that may be in UTF-8. After the
//! `GETCHAR` macros of pcre2_intmodedep.h.

/// Reads the character at a position and moves the position after it. In
/// UTF mode the character may have several bytes. The string was checked
/// before, unless the caller asked for no check. A character that is cut
/// off by the end of the string is then completed with zero bits, and the
/// position stays inside the string.
pub(crate) fn get_char_inc(text: &[u8], ptr: &mut usize, utf: bool) -> u32 {
    let first = text[*ptr];
    *ptr += 1;
    if !utf || first < 0xc0 {
        return u32::from(first);
    }
    let (additional, mut c) = match first {
        0xc0..=0xdf => (1, u32::from(first & 0x1f)),
        0xe0..=0xef => (2, u32::from(first & 0x0f)),
        0xf0..=0xf7 => (3, u32::from(first & 0x07)),
        0xf8..=0xfb => (4, u32::from(first & 0x03)),
        _ => (5, u32::from(first & 0x01)),
    };
    for _ in 0..additional {
        let next = text.get(*ptr).copied().unwrap_or(0);
        if *ptr < text.len() {
            *ptr += 1;
        }
        c = (c << 6) | u32::from(next & 0x3f);
    }
    c
}

/// Moves a position to the start of the next character in UTF mode.
pub(crate) fn forward_char(text: &[u8], mut ptr: usize, utf: bool) -> usize {
    if utf {
        while ptr < text.len() && text[ptr] & 0xc0 == 0x80 {
            ptr += 1;
        }
    }
    ptr
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_are_read_by_the_mode() {
        let read = |text: &[u8], utf| {
            let mut ptr = 0;
            (get_char_inc(text, &mut ptr, utf), ptr)
        };
        assert_eq!(read(b"a", true), (0x61, 1));
        assert_eq!(read("é".as_bytes(), true), (0xe9, 2));
        assert_eq!(read("é".as_bytes(), false), (0xc3, 1));
        assert_eq!(read("€".as_bytes(), true), (0x20ac, 3));
        assert_eq!(read("😀".as_bytes(), true), (0x1f600, 4));
        // A continuation byte at the position is a character of its own.
        assert_eq!(read(b"\x85", true), (0x85, 1));
        // A character that is cut off does not move the position past the
        // end.
        assert_eq!(read(b"\xe2\x82", true).1, 2);
        assert_eq!(read(b"\xf0", true).1, 1);
        assert_eq!(read(b"\xfd", true).1, 1);
    }

    #[test]
    fn forward_skips_continuation_bytes_in_utf_mode() {
        let text = "aé€".as_bytes();
        assert_eq!(forward_char(text, 2, true), 3);
        assert_eq!(forward_char(text, 4, true), 6);
        assert_eq!(forward_char(text, 1, true), 1);
        assert_eq!(forward_char(text, 2, false), 2);
        assert_eq!(forward_char(text, 6, true), 6);
    }
}
