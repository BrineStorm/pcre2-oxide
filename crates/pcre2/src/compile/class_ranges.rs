//! The characters of a class in UTF mode, as ranges in order and as the
//! lists of characters of an extended class. After `parse_class()` and
//! `compile_optimize_class()` in pcre2_compile_class.c.
//!
//! The 8-bit library has characters from 256 on in UTF mode only, so its
//! highest character is always the last code point. The wide libraries
//! have them in every mode, and the 32-bit one has a list more for the
//! characters from 0x80000000 on.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::class::{HSPACE_LIST, VSPACE_LIST};
use super::escape::{ESC_h, ESC_p, ESC_v, ESC_D, ESC_H, ESC_P, ESC_S, ESC_V, ESC_W};
use super::generate::Generator;
use super::meta::*;
use crate::consts::*;
use crate::internal::*;

/// The ranges of a class with fewer of them from 256 on become items of
/// the class, and lists are made from this count on.
const LEAST_RANGES_OF_LISTS: usize = 6;

/// The first character of each list, from the last list to the first.
/// `char_list_starts` of the original. The first entry is for the 32-bit
/// library alone.
const CHAR_LIST_STARTS: [u32; 4] = [
    XCL_CHAR_LIST_HIGH_32_START,
    XCL_CHAR_LIST_LOW_32_START,
    XCL_CHAR_LIST_HIGH_16_START,
    XCL_CHAR_LIST_LOW_16_START,
];

/// The characters of a class, `class_ranges` of the original.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ClassRanges {
    /// The ranges in order, each with its first and its last character. No
    /// two of them overlap or touch. With lists these are only the ranges
    /// that start below 256, which the map of the class takes.
    pub ranges: Vec<(u32, u32)>,
    /// What each list starts with and how many items it has, the bits
    /// after `XCL_LIST` in the code.
    pub char_lists_types: u16,
    /// The lists of the characters from 256 on, as they stand before the
    /// code. Empty for a class with few ranges.
    pub char_lists: Vec<u8>,
}

/// The index in the table of ranges without case of the range that has a
/// character or that follows it. `get_nocase_range()` of the original.
fn get_nocase_range(c: u32) -> usize {
    let mut left = 0;
    let mut right = UCD_NOCASE_RANGES_SIZE as usize;
    if c > MAX_UTF_CODE_POINT {
        return right;
    }

    let table = |index: usize| UCD_NOCASE_RANGES.get(index).copied().unwrap_or(NOTACHAR);
    loop {
        // The end of the range in the middle.
        let middle = ((left + right) >> 1) | 0x1;
        if table(middle) <= c {
            left = middle + 1;
        } else if middle > 1 && table(middle - 2) > c {
            right = middle - 1;
        } else {
            return middle - 1;
        }
    }
}

/// Adds a range and the other cases of its characters to the ranges.
/// `utf_caseless_extend()` of the original. Another case next to the range
/// widens it, and any other one becomes a range of its own.
///
/// `limit` is the highest other case that the class can have. It is below
/// the last code point in the 16-bit library without UTF mode alone.
fn utf_caseless_extend(
    start: u32,
    end: u32,
    xoptions: u32,
    limit: u32,
    buffer: &mut Vec<(u32, u32)>,
) {
    let table = |index: usize| UCD_NOCASE_RANGES.get(index).copied().unwrap_or(NOTACHAR);
    let mut new_start = start;
    let mut new_end = end;
    let mut c = start;
    let mut skip_range = get_nocase_range(c);
    let mut skip_start = table(skip_range);

    // The parser lets no character above the last code point into a class
    // in UTF mode.
    while c <= end.min(MAX_UTF_CODE_POINT) {
        // The long ranges of characters without case are stepped over.
        if c > skip_start {
            c = table(skip_range + 1);
            skip_range += 2;
            skip_start = table(skip_range);
            continue;
        }

        let caseset = Generator::<u8>::caseset_of(xoptions, c);
        let mut pair = [c, NOTACHAR, NOTACHAR];
        let list = if caseset != 0 {
            UCD_CASELESS_SETS.get(caseset as usize..).unwrap_or(&[])
        } else {
            let other = ucd_othercase(c);
            if other != c {
                pair[1] = other;
            }
            &pair[..]
        };
        c += 1;

        for &other in list.iter().take_while(|&&other| other != NOTACHAR) {
            if other > limit {
                continue;
            }
            if other < new_start {
                if other + 1 == new_start {
                    new_start -= 1;
                    continue;
                }
            } else if other > new_end {
                if other - 1 == new_end {
                    new_end += 1;
                    continue;
                }
            } else {
                continue;
            }
            buffer.push((other, other));
        }
    }

    buffer.push((new_start, new_end));
}

/// The runs of consecutive characters of a list in order that ends with
/// `NOTACHAR`.
fn runs_of(list: &[u32]) -> Vec<(u32, u32)> {
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for &c in list.iter().take_while(|&&c| c != NOTACHAR) {
        match runs.last_mut() {
            Some(last) if last.1.wrapping_add(1) == c => last.1 = c,
            _ => runs.push((c, c)),
        }
    }
    runs
}

/// Adds the characters of a list. `append_char_list()` of the original.
fn append_char_list(list: &[u32], buffer: &mut Vec<(u32, u32)>) {
    buffer.extend(runs_of(list));
}

/// Adds the characters that a list lacks. `append_negated_char_list()` of
/// the original. No list starts with the character zero.
fn append_negated_char_list(list: &[u32], buffer: &mut Vec<(u32, u32)>, max_char: u32) {
    let mut start = 0;
    for (first, last) in runs_of(list) {
        buffer.push((start, first.wrapping_sub(1)));
        start = last.wrapping_add(1);
    }
    buffer.push((start, max_char));
}

/// Collects the characters of a class as ranges, in the order of the
/// class. `parse_class()` of the original, which runs once for the count
/// and once more for the ranges.
///
/// `ptr` is the index of the first item of the class in the parsed
/// pattern. With `caseless` the other cases of the characters are added,
/// up to `case_limit`. `max_char` is the highest character,
/// `get_highest_char()`.
fn parse_class(
    parsed: &[u32],
    mut ptr: usize,
    caseless: bool,
    xoptions: u32,
    max_char: u32,
    case_limit: u32,
) -> Vec<(u32, u32)> {
    let at = |index: usize| parsed.get(index).copied().unwrap_or(META_END);
    let mut buffer = Vec::new();

    loop {
        let item = at(ptr);
        match meta_code(item) {
            META_ESCAPE => {
                let escape = meta_data(item) as i32;
                match escape {
                    // A negated type has every character from 256 on.
                    ESC_D | ESC_W | ESC_S => buffer.push((0x100, max_char)),
                    ESC_h => append_char_list(&HSPACE_LIST, &mut buffer),
                    ESC_H => append_negated_char_list(&HSPACE_LIST, &mut buffer, max_char),
                    ESC_v => append_char_list(&VSPACE_LIST, &mut buffer),
                    ESC_V => append_negated_char_list(&VSPACE_LIST, &mut buffer, max_char),
                    // A property stays an item of the class, but the one
                    // for any character is a range.
                    ESC_p | ESC_P => {
                        ptr += 1;
                        if escape == ESC_p && at(ptr) >> 16 == u32::from(PT_ANY) {
                            buffer.push((0, max_char));
                        }
                    }
                    _ => {}
                }
                ptr += 1;
                continue;
            }
            META_POSIX_NEG => {
                buffer.push((0x100, max_char));
                ptr += 2;
                continue;
            }
            META_POSIX => {
                ptr += 2;
                continue;
            }
            // A literal that is as big as the codes of a parsed pattern.
            META_BIGVALUE => ptr += 1,
            // Anything else that is no literal ends the class.
            _ => {
                if item >= META_END {
                    return buffer;
                }
            }
        }

        let start_char = at(ptr);
        let next = at(ptr + 1);
        if next == META_RANGE_LITERAL || next == META_RANGE_ESCAPED {
            ptr += 2;
            if at(ptr) == META_BIGVALUE {
                ptr += 1;
            }
        }
        let end_char = at(ptr);
        ptr += 1;

        if caseless {
            utf_caseless_extend(start_char, end_char, xoptions, case_limit, &mut buffer);
        } else {
            buffer.push((start_char, end_char));
        }
    }
}

/// Makes the lists of characters from the ranges, which are in order, and
/// tells how many ranges are left for the map. The second half of
/// `compile_optimize_class()` of the original.
///
/// There is a list for the characters up to 0x7fff, one for the rest of
/// those of 16 bits and one for the higher ones, which the 32-bit library
/// divides at 0x80000000 into two lists. A list has the ends of
/// its ranges, each marked with `XCL_CHAR_END`, and before an end the
/// start of a range of more than one character. A list of three or more
/// items starts with their count. The original writes the lists from the
/// last range down, in the byte order of the machine, and so does this
/// function before it turns the bytes around.
fn char_lists_of(ranges: &[(u32, u32)], cranges: &mut ClassRanges, width: u32) -> usize {
    let Some(mut dst) = ranges.len().checked_sub(1) else {
        return 0;
    };
    let mut written: Vec<u8> = Vec::new();
    let mut write = |wide: bool, value: u32| {
        if wide {
            written.extend(value.to_ne_bytes().iter().rev());
        } else {
            written.extend((value as u16).to_ne_bytes().iter().rev());
        }
    };

    let (lists, mut char_list_end) = if width == 32 {
        (&CHAR_LIST_STARTS[..], XCL_CHAR_LIST_HIGH_32_END)
    } else {
        (&CHAR_LIST_STARTS[1..], XCL_CHAR_LIST_LOW_32_END)
    };
    let mut starts = lists.iter().copied();
    let mut char_list_start = starts.next().unwrap_or(XCL_CHAR_LIST_LOW_16_START);
    let mut types = 0;
    let mut count = 0;
    let mut shift = (lists.len() as u32 - 1) * XCL_TYPE_BIT_LEN;
    let (mut range_start, mut range_end) = ranges[dst];

    loop {
        let wide = char_list_start >= XCL_CHAR_LIST_LOW_32_START;

        if range_start >= char_list_start {
            // A range up to the end of the list needs no end.
            if range_start == range_end || range_end < char_list_end {
                count += 1;
                write(wide, (range_end << XCL_CHAR_SHIFT) | XCL_CHAR_END);
            }

            if range_start < range_end {
                if range_start > char_list_start {
                    count += 1;
                    write(wide, range_start << XCL_CHAR_SHIFT);
                } else {
                    types |= XCL_BEGIN_WITH_RANGE << shift;
                }
            }

            if dst > 0 {
                dst -= 1;
                (range_start, range_end) = ranges[dst];
                continue;
            }
            range_start = 0;
            range_end = 0;
        }

        // A range that starts in a list below ends in this one.
        if range_end >= char_list_start {
            if range_end < char_list_end {
                count += 1;
                write(wide, (range_end << XCL_CHAR_SHIFT) | XCL_CHAR_END);
            }
            types |= XCL_BEGIN_WITH_RANGE << shift;
        }

        if count >= XCL_ITEM_COUNT_MASK {
            types |= XCL_ITEM_COUNT_MASK << shift;
            write(wide, count);
        } else {
            types |= count << shift;
        }

        if range_end < XCL_CHAR_LIST_LOW_16_START || shift == 0 {
            break;
        }

        char_list_end = char_list_start - 1;
        char_list_start = starts.next().unwrap_or(XCL_CHAR_LIST_LOW_16_START);
        count = 0;
        shift -= XCL_TYPE_BIT_LEN;
    }

    written.reverse();
    cranges.char_lists = written;
    cranges.char_lists_types = types as u16;

    // The range at which the lists stopped starts below 256 or is the
    // first one of the lists.
    if ranges[dst].0 < XCL_CHAR_LIST_LOW_16_START {
        dst + 1
    } else {
        dst
    }
}

/// Puts the characters of a class into ranges in order and, when the class
/// has many ranges from 256 on, into lists of characters.
/// `compile_optimize_class()` of the original.
///
/// `start_ptr` is the index of the first item of the class in the parsed
/// pattern. `width` is the width of the code units in bits.
pub(super) fn compile_optimize_class(
    parsed: &[u32],
    start_ptr: usize,
    options: u32,
    xoptions: u32,
    max_char: u32,
    width: u32,
) -> ClassRanges {
    let caseless = options & PCRE2_CASELESS != 0 && options & (PCRE2_UTF | PCRE2_UCP) != 0;
    // Without UTF mode a code unit of 16 bits has no room for another case
    // above 0xffff.
    let case_limit = if width == 16 && options & PCRE2_UTF == 0 {
        0xffff
    } else {
        MAX_UTF_CODE_POINT
    };
    let mut buffer = parse_class(parsed, start_ptr, caseless, xoptions, max_char, case_limit);
    let mut cranges = ClassRanges::default();

    // The original sorts the ranges by their starts in place. The order of
    // ranges with one start makes no difference to the merged ranges.
    buffer.sort_unstable();
    let mut ranges: Vec<(u32, u32)> = Vec::with_capacity(buffer.len());
    for (start, end) in buffer {
        match ranges.last_mut() {
            Some(last) if last.1.saturating_add(1) >= start => last.1 = last.1.max(end),
            _ => ranges.push((start, end)),
        }
    }

    // The ranges that end below 256 are in the map only. The last range is
    // not looked at, like in the original.
    let high = ranges.len().saturating_sub(1);
    let low = ranges[..high]
        .iter()
        .take_while(|range| range.1 < 0x100)
        .count();
    if high - low >= LEAST_RANGES_OF_LISTS - 1 {
        let kept = char_lists_of(&ranges, &mut cranges, width);
        ranges.truncate(kept);
    }
    cranges.ranges = ranges;
    cranges
}

#[cfg(test)]
mod tests {
    use super::super::test_support::parse_with;
    use super::*;

    fn ranges_of(pattern: &[u8], options: u32, xoptions: u32) -> ClassRanges {
        let parsed = parse_with(pattern, options | PCRE2_UTF, xoptions).expect("a valid pattern");
        assert!(matches!(parsed[0], META_CLASS | META_CLASS_NOT));
        compile_optimize_class(
            &parsed,
            1,
            options | PCRE2_UTF,
            xoptions,
            MAX_UTF_CODE_POINT,
            8,
        )
    }

    #[test]
    fn range_without_case_is_found_for_every_character() {
        let size = UCD_NOCASE_RANGES_SIZE as usize;
        for c in 0..=MAX_UTF_CODE_POINT + 1 {
            let index = get_nocase_range(c);
            assert!(index.is_multiple_of(2) && index <= size);
            // The range has the character or is the first one after it.
            assert!(UCD_NOCASE_RANGES[index + 1] > c);
            assert!(index == 0 || UCD_NOCASE_RANGES[index - 1] <= c);
        }
        assert_eq!(get_nocase_range(u32::MAX), size);
    }

    #[test]
    fn ranges_are_sorted_and_merged() {
        let cranges = ranges_of("[x-zb\\x{100}-\\x{200}a\\x{201}c\\x{300}]".as_bytes(), 0, 0);
        assert_eq!(
            cranges.ranges,
            [(0x61, 0x63), (0x78, 0x7a), (0x100, 0x201), (0x300, 0x300)]
        );
        assert!(cranges.char_lists.is_empty());

        // One range inside another, and the highest character.
        let cranges = ranges_of(b"[a-zc-f\\x{10ffff}\\x{10fffe}]", 0, 0);
        assert_eq!(cranges.ranges, [(0x61, 0x7a), (0x10fffe, 0x10ffff)]);
    }

    #[test]
    fn escapes_and_posix_classes_give_their_ranges() {
        assert_eq!(ranges_of(b"[\\d]", 0, 0).ranges, []);
        assert_eq!(ranges_of(b"[\\D]", 0, 0).ranges, [(0x100, 0x10ffff)]);
        assert_eq!(ranges_of(b"[[:^alpha:]]", 0, 0).ranges, [(0x100, 0x10ffff)]);
        assert_eq!(ranges_of(b"[[:alpha:]\\P{Any}]", 0, 0).ranges, []);
        assert_eq!(ranges_of(b"[\\p{Any}]", 0, 0).ranges, [(0, 0x10ffff)]);
        assert_eq!(
            ranges_of(b"[\\v]", 0, 0).ranges,
            [(0x0a, 0x0d), (0x85, 0x85), (0x2028, 0x2029)]
        );
        assert_eq!(
            ranges_of(b"[\\V]", 0, 0).ranges,
            [(0, 0x09), (0x0e, 0x84), (0x86, 0x2027), (0x202a, 0x10ffff)]
        );
        // \h has more than five ranges from 256 on, so they are in lists
        // and the ranges below 256 stay.
        let cranges = ranges_of(b"[\\h]", 0, 0);
        assert_eq!(cranges.ranges, [(0x09, 0x09), (0x20, 0x20), (0xa0, 0xa0)]);
        assert!(!cranges.char_lists.is_empty());
    }

    #[test]
    fn other_cases_widen_a_range_or_stand_alone() {
        // The other cases of a range of letters are a range again, and the
        // Kelvin sign and the long s come from the sets of k and s.
        assert_eq!(
            ranges_of(b"[a-z]", PCRE2_CASELESS, 0).ranges,
            [(0x41, 0x5a), (0x61, 0x7a), (0x17f, 0x17f), (0x212a, 0x212a)]
        );
        assert_eq!(
            ranges_of(b"[a-z]", PCRE2_CASELESS, PCRE2_EXTRA_CASELESS_RESTRICT).ranges,
            [(0x41, 0x5a), (0x61, 0x7a)]
        );
        // The Turkish rules pair i with the dotted capital and I with the
        // dotless small letter.
        assert_eq!(
            ranges_of(b"[i]", PCRE2_CASELESS, PCRE2_EXTRA_TURKISH_CASING).ranges,
            [(0x69, 0x69), (0x130, 0x130)]
        );
        // A long range of characters without case is stepped over.
        assert_eq!(
            ranges_of("[\\x{3400}-\\x{9fff}]".as_bytes(), PCRE2_CASELESS, 0).ranges,
            [(0x3400, 0x9fff)]
        );
    }

    #[test]
    fn lists_have_ends_starts_and_counts() {
        let u16s = |values: &[u16]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_ne_bytes())
                .collect()
        };

        // Six single characters. The count of the list comes first.
        let cranges = ranges_of(
            "[\\x{100}\\x{102}\\x{104}\\x{106}\\x{108}\\x{10a}]".as_bytes(),
            0,
            0,
        );
        assert_eq!(cranges.ranges, []);
        assert_eq!(cranges.char_lists_types, XCL_ITEM_COUNT_MASK as u16);
        assert_eq!(
            cranges.char_lists,
            u16s(&[6, 0x201, 0x205, 0x209, 0x20d, 0x211, 0x215])
        );

        // A range from below 256 starts the first list and stays for the
        // map. A range over the border of two lists has its start in the
        // first and its end in the second, which starts with a range.
        let cranges = ranges_of(
            "[a-\\x{101}\\x{200}\\x{300}\\x{400}\\x{500}\\x{7000}-\\x{8001}\\x{10000}]".as_bytes(),
            0,
            0,
        );
        assert_eq!(cranges.ranges, [(0x61, 0x101)]);
        let low = XCL_BEGIN_WITH_RANGE | XCL_ITEM_COUNT_MASK;
        let high = XCL_BEGIN_WITH_RANGE | 1;
        let wide = 1;
        assert_eq!(
            u32::from(cranges.char_lists_types),
            low | (high << XCL_TYPE_BIT_LEN) | (wide << (2 * XCL_TYPE_BIT_LEN))
        );
        let mut lists = u16s(&[6, 0x203, 0x401, 0x601, 0x801, 0xa01, 0xe000, 0x0003]);
        lists.extend(0x20001u32.to_ne_bytes());
        assert_eq!(cranges.char_lists, lists);
    }
}
