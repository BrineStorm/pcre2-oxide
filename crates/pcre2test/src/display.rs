//! Helpers for showing strings and error offsets. After `utf8_to_ord()`,
//! `utf16_to_ord()` and `error_direction()` in pcre2test.c and the `ptrunc`
//! functions of the three widths in pcre2test_inc.h.

use pcre2_oxide::raw::CodeUnit;

// The tables of the original definition of UTF-8 in RFC 2279, with values
// up to 0x7fffffff in up to six bytes. The library knows only RFC 3629,
// and the driver needs the old form to make invalid UTF and to show values
// above the code points.

/// The greatest code point that fits into `n + 1` bytes.
const RFC2279_UTF8_TABLE1: [u32; 6] = [0x7f, 0x7ff, 0xffff, 0x1f_ffff, 0x3ff_ffff, 0x7fff_ffff];

/// The marker bits of the first byte of a character with `n` more bytes.
const RFC2279_UTF8_TABLE2: [u8; 6] = [0, 0xc0, 0xe0, 0xf0, 0xf8, 0xfc];

/// The first byte of a UTF-8 character with `n` more bytes keeps the bits
/// of this mask as data.
const RFC2279_UTF8_TABLE3: [u32; 6] = [0xff, 0x1f, 0x0f, 0x07, 0x03, 0x01];

/// Reads one UTF-8 character from the start of `bytes`, which is not empty.
/// The original definition of UTF-8 is used, with values up to 0x7fffffff
/// in up to six bytes, which the tests use to make invalid code points.
/// The bytes are the 8-bit code units of the driver in any of its modes.
///
/// Returns the number of bytes and the code point. For a malformed
/// character the number is zero or negative, the negated offset of the
/// byte that is wrong, and the code point is no value to use.
pub(crate) fn utf8_to_ord<U: CodeUnit>(bytes: &[U]) -> (i32, u32) {
    let byte = |index: usize| bytes.get(index).map(|&unit| unit.to_u32() as u8);
    let Some(first) = byte(0) else {
        return (0, 0);
    };
    let c = u32::from(first);

    // The count of leading one bits tells the number of additional bytes.
    let additional = first.leading_ones() as usize;
    if additional == 0 {
        return (1, c);
    }
    let additional = additional - 1;
    if additional == 0 || additional > 5 {
        return (0, 0);
    }

    let mut shift = 6 * additional;
    let mut d = (c & RFC2279_UTF8_TABLE3[additional]) << shift;
    for j in 0..additional {
        let Some(next) = byte(j + 1) else {
            return (0, 0);
        };
        if next & 0xc0 != 0x80 {
            return (-(j as i32 + 1), 0);
        }
        shift -= 6;
        d |= u32::from(next & 0x3f) << shift;
    }

    // The encoding must be the shortest one for the value.
    let needed = RFC2279_UTF8_TABLE1
        .iter()
        .position(|&greatest| d <= greatest)
        .unwrap_or(RFC2279_UTF8_TABLE1.len());
    if needed != additional {
        return (-(additional as i32 + 1), 0);
    }
    (additional as i32 + 1, d)
}

/// Reads one UTF-16 character from the start of `units`, which is not
/// empty, `utf16_to_ord()`. Returns the number of code units and the code
/// point, or -1 for a surrogate that is no part of a pair.
fn utf16_to_ord<U: CodeUnit>(units: &[U]) -> (i32, u32) {
    let c = units[0].to_u32();
    if (0xdc00..=0xdfff).contains(&c) {
        return (-1, 0);
    }
    if (0xd800..0xdc00).contains(&c) {
        return match units.get(1).map(|&unit| unit.to_u32()) {
            Some(low @ 0xdc00..=0xdfff) => (2, ((c & 0x3ff) << 10) + (low & 0x3ff) + 0x10000),
            _ => (-1, 0),
        };
    }
    (1, c)
}

/// Reads one character in the UTF form of the width from the start of a
/// text, which is not empty, `utf_to_ord` of pcre2test_inc.h. A code unit
/// of 32 bits is a character.
pub(crate) fn utf_to_ord<U: CodeUnit>(text: &[U]) -> (i32, u32) {
    match U::WIDTH {
        8 => utf8_to_ord(text),
        16 => utf16_to_ord(text),
        _ => (1, text[0].to_u32()),
    }
}

/// Writes a value up to 0x7fffffff in UTF-8 of RFC 2279 at the start of a
/// buffer and returns the number of bytes, `ord_to_utf8()`. A larger value
/// is written like 0x7fffffff, with its high bits cut off.
pub(crate) fn ord_to_utf8(cvalue: u32, buffer: &mut [u8; 6]) -> usize {
    let additional = RFC2279_UTF8_TABLE1
        .iter()
        .position(|&greatest| cvalue <= greatest)
        .unwrap_or(5);
    let mut value = cvalue;
    for byte in buffer[1..=additional].iter_mut().rev() {
        *byte = 0x80 | (value & 0x3f) as u8;
        value >>= 6;
    }
    buffer[0] = RFC2279_UTF8_TABLE2[additional] | value as u8;
    additional + 1
}

/// Writes a character in UTF-8, `ord_to_utf8()`, as the driver shows the
/// characters of the wide modes. A value above 0x7fffffff has no such
/// form and writes nothing.
pub(crate) fn put_utf8(out: &mut Vec<u8>, c: u32) {
    if c <= 0x7fff_ffff {
        let mut buffer = [0; 6];
        let length = ord_to_utf8(c, &mut buffer);
        out.extend_from_slice(&buffer[..length]);
    }
}

/// Tells to which side of its offset a compile error refers. The standard
/// offset is just after the affected part of the pattern, so most errors
/// refer to the left.
///
/// Returns 1 for the left, 2 for the right, 3 for both sides, 0 for an
/// error without a place in the pattern, whose offset is zero, and -1 for
/// an error number that the original does not expect.
pub(crate) fn error_direction(code: i32, offset: usize) -> i32 {
    match code {
        // Errors that do not affect a specific part of the pattern, such as
        // bad options or a pattern that is too large.
        116 | 117 | 120 | 121 | 132 | 133 | 186 | 188 | 191 | 192 | 201 | 204 | 205 | 206 => 0,
        // Errors about a group or a lookaround, which is identified by its
        // start, and the errors of invalid UTF strings.
        -28..=-3 | 119 | 125 | 127 | 135 | 136 | 154 | 181 | 184 | 187 | 200 | 207 => 2,
        // A bad reference to a group, and \K in a lookaround.
        115 | 199 => 3,
        // UTF or UCP is disabled. The offset is zero when an option asks for
        // it and points after the item when the pattern asks for it.
        174 | 175 => i32::from(offset > 0),
        // Internal and obsolete errors.
        110 | 123 | 131 | 152 | 153 | 156 | 159 | 163 | 170 | 180 | 189 | 190 => -1,
        101..=219 => 1,
        _ => -1,
    }
}

/// `ptrunc()` in a colour of the output file.
pub(crate) fn ptrunc_in<U: CodeUnit>(
    out: &mut Vec<u8>,
    clr: crate::colour::Clr,
    pattern: &[U],
    offset: usize,
    left: bool,
    utf: bool,
) {
    let on = crate::colour::output_colour();
    crate::colour::coloured_with(out, on, clr, |out| {
        ptrunc(out, pattern, offset, left, utf);
    });
}

/// Appends up to ten characters of a pattern, the ones before the offset
/// when `left` is set and the ones after it otherwise. Three dots mark the
/// side on which the pattern goes on. `ptrunc_8()`, `ptrunc_16()` and
/// `ptrunc_32()` of pcre2test_inc.h.
pub(crate) fn ptrunc<U: CodeUnit>(
    out: &mut Vec<u8>,
    pattern: &[U],
    offset: usize,
    left: bool,
    utf: bool,
) {
    // A code unit that continues a character in UTF-8 or UTF-16. In 32
    // bits every code unit counts.
    let is_continuation = |index: usize| {
        let c = pattern[index].to_u32();
        match U::WIDTH {
            8 => utf && c & 0xc0 == 0x80,
            16 => utf && c & 0xfc00 == 0xdc00,
            _ => false,
        }
    };
    let mut start = offset.min(pattern.len());
    let mut end = start;
    let mut printed = 0;

    if left {
        while start > 0 && printed < 10 {
            printed += 1;
            start -= 1;
            while start > 0 && is_continuation(start) {
                start -= 1;
            }
        }
    } else {
        while end < pattern.len() && printed < 10 {
            printed += 1;
            end += 1;
            while end < pattern.len() && is_continuation(end) {
                end += 1;
            }
        }
    }

    if left && start > 0 {
        out.extend_from_slice(b"...");
    }
    if U::WIDTH == 8 {
        out.extend(pattern[start..end].iter().map(|&c| c.to_u32() as u8));
    } else {
        // The wide modes show a character above 255, or above 127 in UTF
        // mode, in UTF-8. A surrogate pair is one character in either mode.
        while start < end {
            let (length, mut c) = utf_to_ord(&pattern[start..end]);
            if length < 0 {
                c = pattern[start].to_u32();
            }
            start += length.max(1) as usize;
            if c > 0xff || (utf && c > 0x7f) {
                put_utf8(out, c);
            } else {
                out.push(c as u8);
            }
        }
    }
    if !left && end < pattern.len() {
        out.extend_from_slice(b"...");
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    use super::*;

    #[test]
    fn utf8_characters_are_decoded() {
        assert_eq!(utf8_to_ord(b"a"), (1, 0x61));
        assert_eq!(utf8_to_ord(b"\xc3\xa9x"), (2, 0xe9));
        assert_eq!(utf8_to_ord(b"\xe2\x82\xac"), (3, 0x20ac));
        assert_eq!(utf8_to_ord(b"\xf0\x9f\x98\x80"), (4, 0x1f600));
        assert_eq!(utf8_to_ord(b"\xf8\x88\x80\x80\x80"), (5, 0x20_0000));
        assert_eq!(utf8_to_ord(b"\xfd\xbf\xbf\xbf\xbf\xbf"), (6, 0x7fff_ffff));
    }

    #[test]
    fn malformed_utf8_is_reported_by_offset() {
        // A continuation byte or an impossible byte at the start.
        assert_eq!(utf8_to_ord(b"\x80").0, 0);
        assert_eq!(utf8_to_ord(b"\xfe").0, 0);
        assert_eq!(utf8_to_ord(b"\xff").0, 0);
        assert_eq!(utf8_to_ord::<u8>(b"").0, 0);
        // The character runs over the end.
        assert_eq!(utf8_to_ord(b"\xc3").0, 0);
        assert_eq!(utf8_to_ord(b"\xe2\x82").0, 0);
        // A byte that is no continuation byte.
        assert_eq!(utf8_to_ord(b"\xc3a").0, -1);
        assert_eq!(utf8_to_ord(b"\xe2\x82a").0, -2);
        // An overlong encoding.
        assert_eq!(utf8_to_ord(b"\xc0\x80").0, -2);
        assert_eq!(utf8_to_ord(b"\xe0\x80\x80").0, -3);
        assert_eq!(utf8_to_ord(b"\xf0\x80\x80\x80").0, -4);
        assert_eq!(utf8_to_ord(b"\xf8\x80\x80\x80\x80").0, -5);
        assert_eq!(utf8_to_ord(b"\xfc\x80\x80\x80\x80\x80").0, -6);
    }

    #[test]
    fn truncated_context_shows_ten_characters_and_dots() {
        let show = |pattern: &[u8], offset, left, utf| {
            let mut out = Vec::new();
            ptrunc(&mut out, pattern, offset, left, utf);
            String::from_utf8_lossy(&out).into_owned()
        };
        let pattern = b"0123456789abcdefghij";
        assert_eq!(show(pattern, 5, true, false), "01234");
        assert_eq!(show(pattern, 10, true, false), "0123456789");
        assert_eq!(show(pattern, 11, true, false), "...123456789a");
        assert_eq!(show(pattern, 5, false, false), "56789abcde...");
        assert_eq!(show(pattern, 10, false, false), "abcdefghij");
        assert_eq!(show(pattern, 20, false, false), "");
        assert_eq!(show(pattern, 0, true, false), "");
        // An offset past the end is taken as the end.
        assert_eq!(show(b"abc", 9, true, false), "abc");

        // In UTF mode a character counts once whatever its length.
        let accents = "ééééééééééééx".as_bytes();
        assert_eq!(show(accents, 24, true, true), "...éééééééééé");
        assert_eq!(show(accents, 24, true, false).len(), 13);
        assert_eq!(show(accents, 0, false, true), "éééééééééé...");
    }

    #[test]
    fn wide_context_is_shown_in_utf8() {
        fn show<U: CodeUnit>(pattern: &[U], offset: usize, left: bool, utf: bool) -> Vec<u8> {
            let mut out = Vec::new();
            ptrunc(&mut out, pattern, offset, left, utf);
            out
        }
        // A surrogate pair is one character, which counts once in UTF mode.
        let pattern: Vec<u16> = "ab😀é0123456789".encode_utf16().collect();
        assert_eq!(show(&pattern, 5, true, true), "ab😀é".as_bytes());
        assert_eq!(show(&pattern, 2, false, true), "😀é01234567...".as_bytes());
        assert_eq!(show(&pattern, 15, true, false), b"...0123456789");
        // Without UTF mode a character up to 255 is written as a byte.
        assert_eq!(show(&pattern, 5, true, false), b"ab\xf0\x9f\x98\x80\xe9");
        assert_eq!(show(&[0xdc00u16, 0x61], 2, true, true), b"\xed\xb0\x80a");

        let pattern = [0x61u32, 0x1f600, 0x100, 0xe9];
        assert_eq!(show(&pattern, 4, true, true), "a😀Āé".as_bytes());
        assert_eq!(
            show(&pattern, 1, false, false),
            b"\xf0\x9f\x98\x80\xc4\x80\xe9"
        );
    }

    #[test]
    fn characters_are_read_in_the_utf_form_of_the_width() {
        assert_eq!(utf_to_ord(&[0xd83du16, 0xde00]), (2, 0x1f600));
        assert_eq!(utf_to_ord(&[0x20acu16, 0xde00]), (1, 0x20ac));
        // A surrogate without its other half is no character.
        assert_eq!(utf_to_ord(&[0xd83du16]).0, -1);
        assert_eq!(utf_to_ord(&[0xd83du16, 0x61]).0, -1);
        assert_eq!(utf_to_ord(&[0xde00u16, 0xd83d]).0, -1);
        assert_eq!(utf_to_ord(&[0xd800u32, 0xdc00]), (1, 0xd800));
        assert_eq!(utf_to_ord("é".as_bytes()), (2, 0xe9));
    }

    /// The numbers of the error codes of pcre2.h by name.
    fn error_numbers(root: &Path) -> BTreeMap<String, i32> {
        let header = std::fs::read_to_string(root.join("upstream/src/pcre2.h.generic"))
            .expect("upstream/src/pcre2.h.generic is missing, clone the original");
        header
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                if words.next() != Some("#define") {
                    return None;
                }
                let name = words.next()?.strip_prefix("PCRE2_ERROR_")?;
                let number = words.next()?.trim_matches(['(', ')']).parse().ok()?;
                Some((name.to_string(), number))
            })
            .collect()
    }

    #[test]
    fn error_directions_match_the_original() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let numbers = error_numbers(&root);
        let source = std::fs::read(root.join("upstream/src/pcre2test.c")).unwrap();
        let source = String::from_utf8_lossy(&source);
        let start = source.find("error_direction(int rc").expect("the function");
        let end = start + source[start..].find("return -1;").unwrap();

        // Every case of the switch with the result of its group.
        let mut expected: BTreeMap<i32, String> = BTreeMap::new();
        let mut group = Vec::new();
        for line in source[start..end].lines() {
            let line = line.trim();
            if let Some(name) = line.strip_prefix("case PCRE2_ERROR_") {
                group.push(numbers[name.trim_end_matches(':')]);
            } else if let Some(result) = line.strip_prefix("return ") {
                let result = result.split(';').next().unwrap().to_string();
                expected.extend(group.drain(..).map(|number| (number, result.clone())));
            }
        }
        assert!(expected.len() > 130, "the switch was not parsed");

        for code in -100..=320 {
            // The spacing of the original changed with clang-format.
            let result = expected.get(&code).map(|result| result.replace(' ', ""));
            let (at_start, later) = match result.as_deref() {
                None => (-1, -1),
                Some("(erroroffset>0)?1:0") => (0, 1),
                Some(result) => {
                    let direction = result.parse().expect("a plain number");
                    (direction, direction)
                }
            };
            assert_eq!(error_direction(code, 0), at_start, "error {code}");
            assert_eq!(error_direction(code, 7), later, "error {code}");
        }
    }
}
