//! Matching of an extended grapheme sequence, after pcre2_extuni.c. Both
//! matchers use it for `\X`.

use crate::code_unit::{get_char_len, CodeUnit};
use crate::ucd::{
    ucd_graphbreak, UCP_GBTABLE, UCP_GB_EXTEND, UCP_GB_EXTENDED_PICTOGRAPHIC,
    UCP_GB_REGIONAL_INDICATOR, UCP_GB_ZWJ,
};

/// An extended grapheme sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cluster {
    /// The position after the sequence.
    pub end: usize,
    /// The characters that follow the first one.
    pub count: usize,
    /// The code units before the sequence that were read to count regional
    /// indicators.
    pub looked_back: usize,
}

/// The start of the regional indicator that ends before a position. It
/// compares code units and decodes no character. The units of an indicator
/// are part of no other character, so the units before the position can be
/// of any kind, and those before the part of the subject that is checked for
/// valid UTF count too.
fn indicator_before<U: CodeUnit>(subject: &[U], ptr: usize, utf: bool) -> Option<usize> {
    let units = match U::WIDTH {
        8 => 4,
        16 => 2,
        _ => 1,
    };
    let start = ptr.checked_sub(units)?;
    let unit = |at: usize| subject.get(start + at).map(|unit| unit.to_u32());
    let found = match U::WIDTH {
        8 => {
            utf && unit(0) == Some(0xf0)
                && unit(1) == Some(0x9f)
                && unit(2) == Some(0x87)
                && matches!(unit(3), Some(0xa6..=0xbf))
        }
        16 => utf && unit(0) == Some(0xd83c) && matches!(unit(1), Some(0xdde6..=0xddff)),
        _ => matches!(unit(0), Some(0x1f1e6..=0x1f1ff)),
    };
    found.then_some(start)
}

/// Finds the end of the extended grapheme sequence that starts with the
/// character `c`. The position `eptr` is the one after `c`, and the subject
/// ends where its slice ends.
pub fn extuni<U: CodeUnit>(c: u32, subject: &[U], mut eptr: usize, utf: bool) -> Cluster {
    let mut was_ep_zwj = false;
    let mut lgb = ucd_graphbreak(c);
    let mut xcount = 0;
    let mut looked_back = 0;

    while eptr < subject.len() {
        let (c, len) = get_char_len(subject, eptr, utf);
        let rgb = ucd_graphbreak(c);
        if UCP_GBTABLE[usize::from(lgb)] & (1 << rgb) == 0 {
            break;
        }

        // ZWJ followed by Extended Pictographic is allowed only if the ZWJ
        // was preceded by Extended Pictographic.
        if lgb == UCP_GB_ZWJ && rgb == UCP_GB_EXTENDED_PICTOGRAPHIC && !was_ep_zwj {
            break;
        }

        // Not breaking between Regional Indicators is allowed only if there
        // are an even number of preceding RIs.
        if lgb == UCP_GB_REGIONAL_INDICATOR && rgb == UCP_GB_REGIONAL_INDICATOR {
            let mut ricount = 0;
            // The left-hand character is an RI too, so it is passed first.
            let mut bptr = indicator_before(subject, eptr, utf).unwrap_or(eptr);
            while let Some(previous) = indicator_before(subject, bptr, utf) {
                bptr = previous;
                ricount += 1;
            }
            looked_back += eptr - bptr;
            if ricount & 1 != 0 {
                break; // Grapheme break required
            }
        }

        // Set a flag when ZWJ follows Extended Pictographic, with optional
        // Extend in between, see the next statement.
        was_ep_zwj = lgb == UCP_GB_EXTENDED_PICTOGRAPHIC && rgb == UCP_GB_ZWJ;

        // If Extend follows Extended_Pictographic, do not update lgb. This
        // allows any number of them before a following ZWJ.
        if rgb != UCP_GB_EXTEND || lgb != UCP_GB_EXTENDED_PICTOGRAPHIC {
            lgb = rgb;
        }

        eptr += len;
        xcount += 1;
    }

    Cluster {
        end: eptr,
        count: xcount,
        looked_back,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utf::get_char_inc;

    /// The byte length of the first grapheme sequence of a text in UTF
    /// mode and the number of characters in it.
    fn first(text: &str) -> (usize, usize) {
        first_from(text, 0)
    }

    /// The same for the sequence that starts at an offset. The text before
    /// the offset is valid and can be looked at.
    fn first_from(text: &str, start: usize) -> (usize, usize) {
        let subject = text.as_bytes();
        let mut eptr = start;
        let c = get_char_inc(subject, &mut eptr, true);
        let cluster = extuni(c, subject, eptr, true);
        (cluster.end - start, cluster.count + 1)
    }

    #[test]
    fn plain_characters_are_sequences_of_their_own() {
        assert_eq!(first("ab"), (1, 1));
        assert_eq!(first("a"), (1, 1));
        assert_eq!(first("éa"), (2, 1));
        assert_eq!(first("😀a"), (4, 1));
        assert_eq!(first(" a"), (1, 1));
    }

    #[test]
    fn line_ends_and_controls() {
        assert_eq!(first("\r\na"), (2, 2));
        assert_eq!(first("\n\r"), (1, 1));
        assert_eq!(first("\r\r\n"), (1, 1));
        // A control takes no mark, and nothing joins a control.
        assert_eq!(first("\r\u{301}"), (1, 1));
        assert_eq!(first("\u{1}\u{301}"), (1, 1));
        assert_eq!(first("a\u{1}"), (1, 1));
        assert_eq!(first("\u{600}\n"), (2, 1));
    }

    #[test]
    fn marks_and_joiners_extend_a_sequence() {
        assert_eq!(first("e\u{301}x"), (3, 2));
        assert_eq!(first("e\u{301}\u{302}\u{303}x"), (7, 4));
        // A spacing mark and a zero width joiner.
        assert_eq!(first("\u{915}\u{93e}x"), (6, 2));
        assert_eq!(first("a\u{200d}b"), (4, 2));
        // A prepended character joins what follows it.
        assert_eq!(first("\u{600}a\u{301}b"), (5, 3));
        assert_eq!(first("\u{600}\u{600}ab"), (5, 3));
    }

    #[test]
    fn hangul_syllables() {
        // L V T
        assert_eq!(first("\u{1100}\u{1161}\u{11a8}a"), (9, 3));
        // L L V
        assert_eq!(first("\u{1100}\u{1100}\u{1161}"), (9, 3));
        // LV T and LVT T
        assert_eq!(first("\u{ac00}\u{11a8}\u{11a8}"), (9, 3));
        assert_eq!(first("\u{ac01}\u{11a8}"), (6, 2));
        // LVT V, T L and V L break.
        assert_eq!(first("\u{ac01}\u{1161}"), (3, 1));
        assert_eq!(first("\u{11a8}\u{1100}"), (3, 1));
        assert_eq!(first("\u{1161}\u{1100}"), (3, 1));
        // LV V
        assert_eq!(first("\u{ac00}\u{1161}"), (6, 2));
    }

    #[test]
    fn emoji_join_through_a_joiner_after_a_pictograph() {
        // Woman, joiner, laptop.
        assert_eq!(first("\u{1f469}\u{200d}\u{1f4bb}a"), (11, 3));
        // A modifier is an Extend character and may stand before the
        // joiner.
        assert_eq!(first("\u{1f469}\u{1f3fd}\u{200d}\u{1f4bb}a"), (15, 4));
        assert_eq!(
            first("\u{1f469}\u{1f3fd}\u{fe0f}\u{200d}\u{1f4bb}\u{200d}\u{1f469}a"),
            (25, 7)
        );
        // Without a pictograph before the joiner the next one starts a new
        // sequence.
        assert_eq!(first("a\u{200d}\u{1f4bb}"), (4, 2));
        assert_eq!(first("\u{200d}\u{1f4bb}"), (3, 1));
        // A mark that is no Extend between the pictograph and the joiner
        // ends the special rule.
        assert_eq!(first("\u{1f469}\u{93e}\u{200d}\u{1f4bb}"), (10, 3));
        // Two pictographs without a joiner.
        assert_eq!(first("\u{1f469}\u{1f4bb}"), (4, 1));
    }

    #[test]
    fn regional_indicators_join_in_pairs() {
        let flags = "\u{1f1e6}\u{1f1e7}\u{1f1e8}\u{1f1e9}\u{1f1ea}";
        assert_eq!(first(flags), (8, 2));
        assert_eq!(first_from(flags, 8), (8, 2));
        assert_eq!(first_from(flags, 16), (4, 1));
        // A sequence that starts at the second indicator of a pair has an
        // odd number of them before it, and does not join the third.
        assert_eq!(first_from(flags, 4), (4, 1));
        assert_eq!(first_from(flags, 12), (4, 1));
        // The table of the original joins an indicator to nothing but an
        // indicator, so a mark after it starts a new sequence.
        assert_eq!(first("\u{1f1e6}\u{301}\u{1f1e7}"), (4, 1));
        assert_eq!(first("a\u{1f1e6}\u{1f1e7}"), (1, 1));
        assert_eq!(first_from("a\u{1f1e6}\u{1f1e7}\u{1f1e8}", 1), (8, 2));
    }

    #[test]
    fn indicators_are_counted_back_to_other_units() {
        let sequence = |subject: &[u8], start: usize| {
            let mut eptr = start;
            let c = get_char_inc(subject, &mut eptr, true);
            extuni(c, subject, eptr, true).end - start
        };
        let flags = "\u{1f1e6}\u{1f1ff}\u{1f1e8}".as_bytes();
        assert_eq!(sequence(flags, 4), 4);
        // Units that are no indicator end the count, also when the text is no
        // valid UTF-8.
        for before in [
            &b"\x80"[..],
            b"\xf0\x9f\x87",
            b"a",
            b"\xff",
            b"\xf0\x9f\x87\xa5",
        ] {
            let text = [before, flags].concat();
            assert_eq!(sequence(&text, before.len()), 8, "{before:x?}");
            assert_eq!(sequence(&text, before.len() + 4), 4, "{before:x?}");
        }

        let wide =
            |subject: &[u16], start: usize| extuni(0x1f1e6, subject, start + 2, true).end - start;
        let (high, low) = (0xd83c, 0xdde6);
        assert_eq!(wide(&[high, low, high, low, high, low], 2), 2);
        assert_eq!(wide(&[0xdc00, high, low, high, low], 1), 4);
        assert_eq!(wide(&[low, high, low, high, low], 1), 4);
        assert_eq!(wide(&[high, high, low, high, low], 1), 4);
    }

    #[test]
    fn indicators_have_the_property_of_the_table() {
        let mut buffer = [0; 4];
        for c in ('\u{1f000}'..='\u{1f3ff}').chain(['a', '\u{e9}', '\u{2028}', '\u{f1e6}']) {
            let is = ucd_graphbreak(u32::from(c)) == UCP_GB_REGIONAL_INDICATOR;
            let bytes = c.encode_utf8(&mut buffer).as_bytes();
            assert_eq!(indicator_before(bytes, bytes.len(), true), is.then_some(0));
            assert_eq!(indicator_before(bytes, bytes.len(), false), None);
            let mut pair = [0; 2];
            let wide = &*c.encode_utf16(&mut pair);
            assert_eq!(indicator_before(wide, wide.len(), true), is.then_some(0));
            assert_eq!(indicator_before(&[u32::from(c)], 1, true), is.then_some(0));
        }
        let outside = (0..=0x10ffff).filter(|c| !(0x1f000..=0x1f3ff).contains(c));
        for c in outside {
            assert_ne!(ucd_graphbreak(c), UCP_GB_REGIONAL_INDICATOR, "{c:x}");
        }
    }

    #[test]
    fn bytes_are_characters_without_utf_mode() {
        let sequence = |subject: &[u8]| {
            let cluster = extuni(u32::from(subject[0]), subject, 1, false);
            (cluster.end, cluster.count)
        };
        assert_eq!(sequence(b"\r\na"), (2, 1));
        assert_eq!(sequence(b"ab"), (1, 0));
        // The bytes of a mark in UTF-8 are no mark here.
        assert_eq!(sequence(b"e\xcc\x81"), (1, 0));
        // U+00AD is a format character with the property Control.
        assert_eq!(sequence(b"a\xad"), (1, 0));
        assert_eq!(sequence(b"a"), (1, 0));
    }

    #[test]
    fn broken_strings_stay_inside_the_subject() {
        // The string was not checked. A character that is cut off, a lone
        // additional byte and a value above the last code point.
        for subject in [
            &b"a\xcc"[..],
            b"a\xf0\x9f",
            b"\xf0\x9f\x87\xa6\xf0\x9f\x87",
            b"a\x80\x80",
            b"a\xfd\xbf\xbf\xbf\xbf\xbf",
            b"\x80\xf0\x9f\x87\xa6\xf0\x9f\x87\xa7",
        ] {
            for start in 0..subject.len() {
                let mut eptr = start;
                let c = get_char_inc(subject, &mut eptr, true);
                let end = extuni(c, subject, eptr, true).end;
                assert!(end >= eptr && end <= subject.len());
            }
        }
        let cluster = |c, subject| {
            let cluster = extuni::<u8>(c, subject, 0, true);
            (cluster.end, cluster.count)
        };
        assert_eq!(cluster(0x61, b""), (0, 0));
        assert_eq!(cluster(u32::MAX, b"\xcc\x81"), (2, 1));
    }

    #[test]
    fn clusters_that_the_review_found_untested() {
        // The values come from the library of the original, as the length
        // in bytes and in characters.
        assert_eq!(first_from("\u{1f1e6}\u{600}\u{1f1e7}", 4), (6, 2));
        assert_eq!(first("\u{1f469}\u{200d}\u{200d}\u{1f469}"), (10, 3));
        assert_eq!(first("\u{600}\u{301}\u{600}"), (4, 2));
        // A cluster that ends with a character of one byte at the end.
        assert_eq!(first("\r\n"), (2, 2));
    }
}
