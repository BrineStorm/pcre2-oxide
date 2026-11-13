//! Recognition of newlines. After pcre2_newline.c and the `IS_NEWLINE` macro
//! of pcre2_internal.h.

use crate::code_unit::CodeUnit;
use crate::consts::{
    PCRE2_NEWLINE_ANY, PCRE2_NEWLINE_ANYCRLF, PCRE2_NEWLINE_CR, PCRE2_NEWLINE_CRLF,
    PCRE2_NEWLINE_LF, PCRE2_NEWLINE_NUL,
};

/// A newline is a fixed string of one or two code units.
pub(crate) const NLTYPE_FIXED: u32 = 0;
/// A newline is any Unicode line ending.
pub(crate) const NLTYPE_ANY: u32 = 1;
/// A newline is CR, LF or CRLF.
pub(crate) const NLTYPE_ANYCRLF: u32 = 2;

/// The newline convention in the form that the matching code tests.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Newline {
    /// One of the `NLTYPE_` values.
    pub nltype: u32,
    /// The length of a fixed newline.
    pub nllen: usize,
    /// The code units of a fixed newline.
    pub nl: [u8; 2],
}

impl Newline {
    /// The form of a newline convention, one of the `PCRE2_NEWLINE_`
    /// values, or `None` for another value. The setup at the start of
    /// `pcre2_compile()`, `pcre2_match()` and `pcre2_dfa_match()`.
    pub(crate) fn from_convention(convention: u32) -> Option<Newline> {
        let fixed = |units: &[u8]| Newline {
            nltype: NLTYPE_FIXED,
            nllen: units.len(),
            nl: [units[0], units.get(1).copied().unwrap_or(0)],
        };
        // A newline of the other kinds has its length found at each one.
        let varying = |nltype| Newline {
            nltype,
            nllen: 0,
            nl: [0, 0],
        };
        Some(match convention {
            PCRE2_NEWLINE_CR => fixed(b"\r"),
            PCRE2_NEWLINE_LF => fixed(b"\n"),
            PCRE2_NEWLINE_NUL => fixed(b"\0"),
            PCRE2_NEWLINE_CRLF => fixed(b"\r\n"),
            PCRE2_NEWLINE_ANY => varying(NLTYPE_ANY),
            PCRE2_NEWLINE_ANYCRLF => varying(NLTYPE_ANYCRLF),
            _ => return None,
        })
    }

    /// Tests for a newline at a position. Returns its length in code
    /// units. `IS_NEWLINE` of the original.
    #[inline]
    pub(crate) fn at<U: CodeUnit>(&self, text: &[U], ptr: usize, utf: bool) -> Option<usize> {
        if self.nltype != NLTYPE_FIXED {
            // Most code units start no newline of either kind, which saves
            // the full test.
            let unit = text.get(ptr)?.to_u32();
            if unit > 0x0d && unit < 0x85 {
                return None;
            }
            return is_newline(text, ptr, self.nltype, utf);
        }
        let is = |at: usize, unit: u8| text[at].to_u32() == u32::from(unit);
        let found = ptr + self.nllen <= text.len()
            && is(ptr, self.nl[0])
            && (self.nllen == 1 || is(ptr + 1, self.nl[1]));
        found.then_some(self.nllen)
    }

    /// Tests for a newline that ends before a position. Returns its length
    /// in code units. `WAS_NEWLINE` of the original.
    pub(crate) fn before<U: CodeUnit>(&self, text: &[U], ptr: usize, utf: bool) -> Option<usize> {
        if self.nltype != NLTYPE_FIXED {
            return was_newline(text, ptr, self.nltype, utf);
        }
        let is = |at: usize, unit: u8| text[at].to_u32() == u32::from(unit);
        let found = ptr >= self.nllen
            && ptr <= text.len()
            && is(ptr - self.nllen, self.nl[0])
            && (self.nllen == 1 || is(ptr - self.nllen + 1, self.nl[1]));
        found.then_some(self.nllen)
    }
}

/// The lengths of NEL and of LS and PS. In 8 bits they have two and three
/// code units in UTF mode. In 16 and 32 bits every one of them has one.
fn unicode_newline_lengths<U: CodeUnit>(utf: bool) -> (usize, usize) {
    if U::WIDTH == 8 {
        (if utf { 2 } else { 1 }, 3)
    } else {
        (1, 1)
    }
}

/// Tests for a newline of the types `NLTYPE_ANY` and `NLTYPE_ANYCRLF` at a
/// position. Returns its length in code units. `PRIV(is_newline)`.
pub(crate) fn is_newline<U: CodeUnit>(
    text: &[U],
    ptr: usize,
    nltype: u32,
    utf: bool,
) -> Option<usize> {
    if ptr >= text.len() {
        return None;
    }
    let mut after = ptr;
    let c = U::get_char_inc(text, &mut after, utf);
    let crlf = if text.get(ptr + 1).map(|unit| unit.to_u32()) == Some(0x0a) {
        2
    } else {
        1
    };
    let (nel, lsps) = unicode_newline_lengths::<U>(utf);

    if nltype == NLTYPE_ANYCRLF {
        return match c {
            0x0a => Some(1),
            0x0d => Some(crlf),
            _ => None,
        };
    }

    match c {
        0x0a..=0x0c => Some(1),
        0x0d => Some(crlf),
        0x85 => Some(nel),
        0x2028 | 0x2029 => Some(lsps),
        _ => None,
    }
}

/// Tests for a newline of the types `NLTYPE_ANY` and `NLTYPE_ANYCRLF` that
/// ends before a position. Returns its length in code units.
/// `PRIV(was_newline)`.
pub(crate) fn was_newline<U: CodeUnit>(
    text: &[U],
    ptr: usize,
    nltype: u32,
    utf: bool,
) -> Option<usize> {
    if ptr == 0 {
        return None;
    }
    let mut start = ptr - 1;
    if utf {
        start = U::back_char(text, start);
    }
    let mut after = start;
    let c = U::get_char_inc(text, &mut after, utf);
    let crlf = if start > 0 && text[start - 1].to_u32() == 0x0d {
        2
    } else {
        1
    };
    let (nel, lsps) = unicode_newline_lengths::<U>(utf);

    if nltype == NLTYPE_ANYCRLF {
        return match c {
            0x0a => Some(crlf),
            0x0d => Some(1),
            _ => None,
        };
    }

    match c {
        0x0a => Some(crlf),
        0x0b..=0x0d => Some(1),
        0x85 => Some(nel),
        0x2028 | 0x2029 => Some(lsps),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newline_before_a_position_has_its_length() {
        assert_eq!(was_newline(b"a\r\nb", 3, NLTYPE_ANYCRLF, false), Some(2));
        assert_eq!(was_newline(b"a\r\nb", 2, NLTYPE_ANYCRLF, false), Some(1));
        assert_eq!(was_newline(b"\nb", 1, NLTYPE_ANY, false), Some(1));
        assert_eq!(was_newline(b"a\x0cb", 2, NLTYPE_ANYCRLF, false), None);
        assert_eq!(was_newline(b"a\x0cb", 2, NLTYPE_ANY, false), Some(1));
        assert_eq!(was_newline(b"a\xe2\x80\xa8", 4, NLTYPE_ANY, true), Some(3));
        assert_eq!(was_newline(b"a\xc2\x85", 3, NLTYPE_ANY, true), Some(2));
        assert_eq!(was_newline(b"a\x85", 2, NLTYPE_ANY, false), Some(1));
        assert_eq!(was_newline(b"ab", 0, NLTYPE_ANY, false), None);
    }

    #[test]
    fn fixed_newline_is_one_or_two_code_units() {
        let lf = Newline {
            nltype: NLTYPE_FIXED,
            nllen: 1,
            nl: [b'\n', 0],
        };
        assert_eq!(lf.at(b"a\nb", 1, false), Some(1));
        assert_eq!(lf.at(b"a\nb", 0, false), None);
        assert_eq!(lf.at(b"a\n", 2, false), None);
        assert_eq!(lf.at(b"a\n", 1, false), Some(1));

        let crlf = Newline {
            nltype: NLTYPE_FIXED,
            nllen: 2,
            nl: *b"\r\n",
        };
        assert_eq!(crlf.at(b"a\r\nb", 1, false), Some(2));
        assert_eq!(crlf.at(b"a\rb", 1, false), None);
        assert_eq!(crlf.at(b"a\r\n", 1, false), Some(2));
        assert_eq!(crlf.at(b"a\r", 1, false), None);
        assert_eq!(crlf.at(b"a\n", 1, false), None);
    }

    #[test]
    fn anycrlf_takes_cr_lf_and_the_pair() {
        let newline = |text: &[u8]| is_newline(text, 0, NLTYPE_ANYCRLF, false);
        assert_eq!(newline(b"\n"), Some(1));
        assert_eq!(newline(b"\r"), Some(1));
        assert_eq!(newline(b"\r\n"), Some(2));
        assert_eq!(newline(b"\rx"), Some(1));
        assert_eq!(newline(b"\x0b"), None);
        assert_eq!(newline(b"\x85"), None);
        assert_eq!(newline(b""), None);
    }

    #[test]
    fn any_takes_the_unicode_line_endings() {
        let newline = |text: &[u8], utf| is_newline(text, 0, NLTYPE_ANY, utf);
        for utf in [false, true] {
            assert_eq!(newline(b"\n", utf), Some(1));
            assert_eq!(newline(b"\x0b", utf), Some(1));
            assert_eq!(newline(b"\x0c", utf), Some(1));
            assert_eq!(newline(b"\r\n", utf), Some(2));
            assert_eq!(newline(b"\r", utf), Some(1));
            assert_eq!(newline(b"a", utf), None);
        }
        // NEL is one byte without UTF and two bytes with it.
        assert_eq!(newline(b"\x85", false), Some(1));
        assert_eq!(newline(b"\x85", true), Some(2));
        assert_eq!(newline(b"\xc2\x85", true), Some(2));
        assert_eq!(newline(b"\xc2\x85", false), None);
        // LS and PS exist in UTF mode only.
        assert_eq!(newline(b"\xe2\x80\xa8", true), Some(3));
        assert_eq!(newline(b"\xe2\x80\xa9", true), Some(3));
        assert_eq!(newline(b"\xe2\x80\xaa", true), None);
        assert_eq!(newline(b"\xe2\x80\xa8", false), None);
        assert_eq!(newline(b"\xe2\x80", true), None);
        // In a string that is no valid UTF-8 the character is decoded as
        // it stands, like in the original.
        assert_eq!(newline(b"\xc0\x0a", true), Some(1));
        assert_eq!(newline(b"\xc2\xc5", true), Some(2));

        let any = Newline {
            nltype: NLTYPE_ANY,
            nllen: 0,
            nl: [0, 0],
        };
        assert_eq!(any.at(b"a\r\n", 1, false), Some(2));
        assert_eq!(any.at(b"a", 1, false), None);
    }
}
