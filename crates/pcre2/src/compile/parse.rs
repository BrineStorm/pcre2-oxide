//! The first pass over a pattern. After `parse_regex()` and its helpers in
//! pcre2_compile.c.
//!
//! The pass turns the pattern into a vector of 32-bit values, the parsed
//! pattern. Escapes are interpreted and comments are removed. The code
//! generator works from the parsed pattern.
//!
//! The pass is ported in parts. A construct that is absent so far ends it
//! with `ERROR_NOT_IMPLEMENTED`.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::errors::*;
use super::escape::{
    check_escape, read_repeat_counts, ESC_b, ESC_d, ESC_g, ESC_h, ESC_k, ESC_p, ESC_s, ESC_ub,
    ESC_v, ESC_w, Repeat, ESC_C, ESC_D, ESC_H, ESC_N, ESC_P, ESC_R, ESC_S, ESC_V, ESC_W, ESC_X,
};
use super::meta::*;
use super::CompileBlock;
use crate::consts::*;
use crate::internal::{CTYPE_SPACE, ERROR_NOT_IMPLEMENTED};
use crate::utf::{forward_char, get_char_inc};

/// The character NEL, which is white space in a pattern in extended mode.
const CHAR_NEL: u32 = 0x85;

/// The state of the pass over a pattern.
struct Parser<'a, 'b> {
    cb: &'b mut CompileBlock<'a>,
    pattern: &'a [u8],
    /// The position in the pattern.
    ptr: usize,
    options: u32,
    xoptions: u32,
    utf: bool,
    auto_callout: bool,
    parsed: Vec<u32>,
    /// The index of the last callout in the parsed pattern.
    previous_callout: Option<usize>,
    /// The item before can take a quantifier.
    okquantifier: bool,
    /// The code of the quantifier that was added last, or zero when the
    /// item before is no quantifier.
    meta_quantifier: u32,
    /// The count of items for which a callout is not managed, because a
    /// callout of the pattern stands before them.
    after_manual_callout: i32,
    /// Inside \Q...\E.
    inescq: bool,
}

impl Parser<'_, '_> {
    /// Adds a literal character, which can be quantified.
    fn literal(&mut self, c: u32) {
        self.parsed.push(c);
        self.okquantifier = true;
    }

    /// Stores an offset into the pattern in the parsed pattern.
    fn put_offset(&mut self, offset: usize) {
        self.parsed.push((offset as u64 >> 32) as u32);
        self.parsed.push(offset as u32);
    }

    /// Records the length of the previous item in the callout before it, and
    /// sets up an automatic callout when they are enabled. Two automatic
    /// callouts in a row are avoided. They would arise for an item that adds
    /// nothing to the parsed pattern.
    fn manage_callouts(&mut self, ptr: usize) {
        if let Some(callout) = self.previous_callout {
            self.parsed[callout + 2] = (ptr as u32).wrapping_sub(self.parsed[callout + 1]);
        }
        if !self.auto_callout {
            self.previous_callout = None;
            return;
        }
        let callout = match self.previous_callout {
            Some(callout)
                if callout + 4 == self.parsed.len() && self.parsed[callout + 3] == 255 =>
            {
                callout
            }
            _ => {
                let callout = self.parsed.len();
                self.parsed.extend([META_CALLOUT_NUMBER, 0, 0, 255]);
                callout
            }
        };
        self.parsed[callout + 1] = ptr as u32;
        self.previous_callout = Some(callout);
    }

    /// Manages the callouts for an item at a position, unless a callout of
    /// the pattern stands before the item. Returns whether it did.
    fn callouts_unless_manual(&mut self, ptr: usize) -> bool {
        let managed = self.after_manual_callout <= 0;
        if managed {
            self.manage_callouts(ptr);
        }
        self.after_manual_callout = self.after_manual_callout.saturating_sub(1);
        managed
    }

    /// Adds \d, \D, \s, \S, \w or \W. With PCRE2_UCP they stand for Unicode
    /// properties unless an option keeps the escape to ASCII.
    fn handle_escdsw(&mut self, escape: i32) -> Result<(), i32> {
        let ascii_option = match escape {
            ESC_D | ESC_d => PCRE2_EXTRA_ASCII_BSD,
            ESC_S | ESC_s => PCRE2_EXTRA_ASCII_BSS,
            _ => PCRE2_EXTRA_ASCII_BSW,
        };
        if self.options & PCRE2_UCP == 0 || self.xoptions & ascii_option != 0 {
            self.parsed.push(META_ESCAPE + escape as u32);
            Ok(())
        } else {
            // Unicode properties are absent so far.
            Err(ERROR_NOT_IMPLEMENTED)
        }
    }

    /// Handles an invalid escape. It is an error, or the character after the
    /// backslash is taken as a literal when the caller asks for that.
    /// `after_backslash` is the position after the backslash.
    fn escape_failed(&mut self, after_backslash: usize, code: i32) -> Result<(), i32> {
        if self.xoptions & PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL == 0 {
            return Err(code);
        }
        self.ptr = after_backslash;
        let c = if self.ptr >= self.pattern.len() {
            u32::from(b'\\')
        } else {
            get_char_inc(self.pattern, &mut self.ptr, self.utf)
        };
        self.literal(c);
        Ok(())
    }

    /// Handles an escape sequence in the main part of a pattern. The
    /// position is after the backslash.
    fn escape_item(&mut self) -> Result<(), i32> {
        let after_backslash = self.ptr;
        let (escape, c) = match check_escape(
            self.pattern,
            &mut self.ptr,
            self.options,
            self.xoptions,
            self.cb.bracount,
            false,
            Some(&mut self.cb.external_flags),
        ) {
            Ok(found) => found,
            Err(code) => return self.escape_failed(after_backslash, code),
        };

        // A data escape or a literal character.
        if escape == 0 {
            self.literal(c);
            return Ok(());
        }

        // A back reference. The offset is kept for the message about a
        // reference to a group that does not exist. A reference to a group
        // below 10 may be two characters long, so it has no room for the
        // offset in the parsed pattern. The offsets of the first such
        // references are kept apart.
        if escape < 0 {
            let offset = self.ptr;
            let group = (-escape - 1) as u32;
            self.parsed.push(META_BACKREF | group);
            if group < 10 {
                let first = &mut self.cb.small_ref_offset[group as usize];
                if *first == PCRE2_UNSET {
                    *first = offset;
                }
            } else {
                self.put_offset(offset);
            }
            self.okquantifier = true;
            return Ok(());
        }

        match escape {
            ESC_C => {
                if self.options & PCRE2_NEVER_BACKSLASH_C != 0 {
                    return self.escape_failed(after_backslash, ERR83);
                }
                self.okquantifier = true;
                self.parsed.push(META_ESCAPE + escape as u32);
            }

            // \u{ that is no hex escape, in the mode of
            // PCRE2_EXTRA_ALT_BSUX. It stands for the two literal
            // characters.
            ESC_ub => {
                self.parsed.push(u32::from(b'u'));
                self.literal(u32::from(b'{'));
            }

            ESC_X | ESC_H | ESC_h | ESC_N | ESC_R | ESC_V | ESC_v => {
                self.okquantifier = true;
                self.parsed.push(META_ESCAPE + escape as u32);
            }

            // Escapes that may change in UCP mode.
            ESC_d | ESC_D | ESC_s | ESC_S | ESC_w | ESC_W => {
                self.okquantifier = true;
                self.handle_escdsw(escape)?;
            }

            // Unicode properties are absent so far.
            ESC_P | ESC_p => return Err(ERROR_NOT_IMPLEMENTED),

            // \k is a back reference by name. \g with quotes or angle
            // brackets is a subroutine call, and with braces it is a
            // reference.
            ESC_g | ESC_k => {
                if !matches!(self.pattern.get(self.ptr), Some(b'{' | b'<' | b'\'')) {
                    let code = if escape == ESC_g { ERR57 } else { ERR69 };
                    return self.escape_failed(after_backslash, code);
                }
                // Names and subroutine calls are absent so far.
                return Err(ERROR_NOT_IMPLEMENTED);
            }

            // \A, \B, \b, \G, \K, \Z and \z cannot be quantified.
            _ => self.parsed.push(META_ESCAPE + escape as u32),
        }
        Ok(())
    }

    /// The pass over a pattern that is a literal string.
    fn parse_literal(&mut self) {
        while self.ptr < self.pattern.len() {
            let thisptr = self.ptr;
            let c = get_char_inc(self.pattern, &mut self.ptr, self.utf);
            if self.auto_callout {
                self.manage_callouts(thisptr);
            }
            self.literal(c);
        }
    }

    /// The pass over a pattern that may contain meta-characters. An error
    /// refers to the position at which the pass stops.
    fn parse(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let end = pattern.len();

        // PCRE2_EXTENDED_MORE implies PCRE2_EXTENDED.
        if self.options & PCRE2_EXTENDED_MORE != 0 {
            self.options |= PCRE2_EXTENDED;
        }

        while self.ptr < end {
            // Get the next character and keep its position for callouts.
            let thisptr = self.ptr;
            let c = get_char_inc(pattern, &mut self.ptr, self.utf);

            // Copy quoted literals until \E.
            if self.inescq {
                if c == u32::from(b'\\') && pattern.get(self.ptr) == Some(&b'E') {
                    self.inescq = false;
                    self.ptr += 1;
                } else {
                    self.callouts_unless_manual(thisptr);
                    self.literal(c);
                    self.meta_quantifier = 0;
                }
                continue;
            }

            // What must not change the quantification state comes first.
            // That is comments, and \Q and \E, so that A\Q\E+ is taken as
            // A+, as in Perl. An isolated \E is ignored.
            if c == u32::from(b'\\') && self.ptr < end {
                let next = pattern[self.ptr];
                if next == b'Q' || next == b'E' {
                    self.inescq = next == b'Q';
                    self.ptr += 1;
                    continue;
                }
            }

            // Skip white space and # comments in extended mode. The white
            // space is the Pattern White Space of Unicode.
            if self.options & PCRE2_EXTENDED != 0 {
                if c < 256 && self.cb.ctypes[c as usize] & CTYPE_SPACE != 0 {
                    continue;
                }
                if c == CHAR_NEL || (c | 1) == 0x200f || (c | 1) == 0x2029 {
                    continue;
                }
                if c == u32::from(b'#') {
                    while self.ptr < end {
                        if let Some(length) = self.cb.newline.at(pattern, self.ptr, self.utf) {
                            self.ptr += length;
                            break;
                        }
                        self.ptr = forward_char(pattern, self.ptr + 1, self.utf);
                    }
                    continue;
                }
            }

            // Skip a bracketed comment.
            if c == u32::from(b'(') && pattern[self.ptr..].starts_with(b"?#") {
                loop {
                    self.ptr += 1;
                    if self.ptr >= end || pattern[self.ptr] == b')' {
                        break;
                    }
                }
                if self.ptr >= end {
                    return Err(ERR18);
                }
                self.ptr += 1;
                continue;
            }

            // If the next item is no quantifier, fill in the length of the
            // callout before it and make an automatic callout if required.
            let quantifier = match u8::try_from(c) {
                Ok(b'*' | b'+' | b'?') => true,
                Ok(b'{') => {
                    let mut tempptr = self.ptr;
                    matches!(
                        read_repeat_counts(pattern, &mut tempptr),
                        Repeat::Counts { .. }
                    )
                }
                _ => false,
            };
            if !quantifier {
                self.callouts_unless_manual(thisptr);
            }

            // Remember the quantification state of the item before, then
            // set the default for this item.
            let prev_okquantifier = self.okquantifier;
            let prev_meta_quantifier = self.meta_quantifier;
            self.okquantifier = false;
            self.meta_quantifier = 0;

            // After a quantifier, ? makes it lazy and + makes it possessive.
            // The code of a quantifier is followed by the codes of its
            // possessive and its lazy form, in that order. This is done here
            // so that comments and white space in between are ignored.
            if prev_meta_quantifier != 0 && (c == u32::from(b'?') || c == u32::from(b'+')) {
                let back = if prev_meta_quantifier == META_MINMAX {
                    3
                } else {
                    1
                };
                let index = self.parsed.len() - back;
                self.parsed[index] = prev_meta_quantifier
                    + if c == u32::from(b'?') {
                        0x0002_0000
                    } else {
                        0x0001_0000
                    };
                continue;
            }

            // Process the next item in the main part of a pattern.
            let mut min_repeat = 0;
            let mut max_repeat = 0;
            match u8::try_from(c).unwrap_or(0) {
                b'\\' => self.escape_item()?,

                b'^' => self.parsed.push(META_CIRCUMFLEX),
                b'$' => self.parsed.push(META_DOLLAR),
                b'.' => {
                    self.parsed.push(META_DOT);
                    self.okquantifier = true;
                }

                b'*' => self.meta_quantifier = META_ASTERISK,
                b'+' => self.meta_quantifier = META_PLUS,
                b'?' => self.meta_quantifier = META_QUERY,

                // What looks like {n,m} and is no quantifier is a literal.
                b'{' => match read_repeat_counts(pattern, &mut self.ptr) {
                    Repeat::Error(code) => return Err(code),
                    Repeat::NotQuantifier => self.literal(c),
                    Repeat::Counts { min, max } => {
                        min_repeat = min;
                        max_repeat = max;
                        self.meta_quantifier = META_MINMAX;
                    }
                },

                // Character classes and groups are absent so far.
                b'[' | b'(' => {
                    self.ptr = thisptr;
                    return Err(ERROR_NOT_IMPLEMENTED);
                }

                b'|' => self.parsed.push(META_ALT),

                // No group is open, so this parenthesis is unmatched.
                b')' => return Err(ERR22),

                // A character that is not special.
                _ => self.literal(c),
            }

            // A quantifier needs an item before it that can be repeated. The
            // check for a following + or ? happens at the top of the loop,
            // after any comments in between are removed.
            if self.meta_quantifier != 0 {
                if !prev_okquantifier {
                    return Err(ERR9);
                }
                self.parsed.push(self.meta_quantifier);
                if self.meta_quantifier == META_MINMAX {
                    self.parsed.push(min_repeat);
                    self.parsed.push(max_repeat);
                }
            }
        }
        Ok(())
    }
}

/// Makes the state for a pass over the pattern of a compile block.
fn new_parser<'a, 'b>(
    ptr: usize,
    options: u32,
    xoptions: u32,
    cb: &'b mut CompileBlock<'a>,
) -> Parser<'a, 'b> {
    Parser {
        pattern: cb.pattern,
        ptr,
        options,
        xoptions,
        utf: options & PCRE2_UTF != 0,
        auto_callout: options & PCRE2_AUTO_CALLOUT != 0,
        parsed: Vec::new(),
        previous_callout: None,
        okquantifier: false,
        meta_quantifier: 0,
        after_manual_callout: 0,
        inescq: false,
        cb,
    }
}

/// Parses a pattern from the given position into `cb.parsed_pattern`. On an
/// error its number is returned and `cb.erroroffset` is set.
pub(crate) fn parse_regex(
    ptr: usize,
    options: u32,
    xoptions: u32,
    cb: &mut CompileBlock,
) -> Result<(), i32> {
    let mut parser = new_parser(ptr, options, xoptions, cb);

    // Leading items for word and line matching, features for the benefit of
    // pcre2grep.
    if xoptions & PCRE2_EXTRA_MATCH_LINE != 0 {
        parser.parsed.extend([META_CIRCUMFLEX, META_NOCAPTURE]);
    } else if xoptions & PCRE2_EXTRA_MATCH_WORD != 0 {
        parser
            .parsed
            .extend([META_ESCAPE + ESC_b as u32, META_NOCAPTURE]);
    }

    let result = if options & PCRE2_LITERAL != 0 {
        parser.parse_literal();
        Ok(())
    } else {
        parser.parse()
    };
    if let Err(code) = result {
        parser.cb.erroroffset = parser.ptr;
        return Err(code);
    }

    // The callout for the final item.
    parser.manage_callouts(parser.ptr);

    // Trailing items for word and line matching.
    if xoptions & PCRE2_EXTRA_MATCH_LINE != 0 {
        parser.parsed.extend([META_KET, META_DOLLAR]);
    } else if xoptions & PCRE2_EXTRA_MATCH_WORD != 0 {
        parser.parsed.extend([META_KET, META_ESCAPE + ESC_b as u32]);
    }

    parser.parsed.push(META_END);
    parser.cb.parsed_pattern = std::mem::take(&mut parser.parsed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::escape::{ESC_z, ESC_A, ESC_B, ESC_G, ESC_K, ESC_Z, REPEAT_UNLIMITED};
    use super::*;
    use crate::internal::{CTYPES_OFFSET, DEFAULT_TABLES, PCRE2_HASBKPORX};
    use crate::newline::{Newline, NLTYPE_ANY, NLTYPE_FIXED};

    const LF: Newline = Newline {
        nltype: NLTYPE_FIXED,
        nllen: 1,
        nl: [b'\n', 0],
    };

    fn block(pattern: &[u8], newline: Newline) -> CompileBlock<'_> {
        CompileBlock {
            pattern,
            ctypes: &DEFAULT_TABLES[CTYPES_OFFSET..],
            newline,
            bracount: 0,
            external_flags: 0,
            erroroffset: 0,
            small_ref_offset: [PCRE2_UNSET; 10],
            parsed_pattern: Vec::new(),
        }
    }

    /// Parses a pattern. Returns the parsed pattern without the final
    /// `META_END`, or the error with its offset.
    fn parse_with(pattern: &[u8], options: u32, xoptions: u32) -> Result<Vec<u32>, (i32, usize)> {
        let mut cb = block(pattern, LF);
        match parse_regex(0, options, xoptions, &mut cb) {
            Ok(()) => {
                assert_eq!(cb.parsed_pattern.pop(), Some(META_END));
                Ok(cb.parsed_pattern)
            }
            Err(code) => Err((code, cb.erroroffset)),
        }
    }

    fn parse(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
        parse_with(pattern, 0, 0)
    }

    fn chars(text: &[u8]) -> Vec<u32> {
        text.iter().map(|&c| u32::from(c)).collect()
    }

    fn esc(escape: i32) -> u32 {
        META_ESCAPE + escape as u32
    }

    const A: u32 = b'a' as u32;
    const B: u32 = b'b' as u32;
    const C: u32 = b'c' as u32;

    #[test]
    fn literals_are_copied() {
        assert_eq!(parse(b""), Ok(vec![]));
        assert_eq!(parse(b"abc"), Ok(vec![A, B, C]));
        assert_eq!(parse(b"a b#c}]"), Ok(chars(b"a b#c}]")));
        assert_eq!(parse(b"\xe9\xff"), Ok(vec![0xe9, 0xff]));
        assert_eq!(
            parse_with("é€".as_bytes(), PCRE2_UTF, 0),
            Ok(vec![0xe9, 0x20ac])
        );
    }

    #[test]
    fn simple_metacharacters_get_their_codes() {
        assert_eq!(
            parse(b"^a$.|b"),
            Ok(vec![META_CIRCUMFLEX, A, META_DOLLAR, META_DOT, META_ALT, B])
        );
        assert_eq!(parse(b"||"), Ok(vec![META_ALT, META_ALT]));
    }

    #[test]
    fn quantifiers_follow_their_items() {
        assert_eq!(
            parse(b"a*b+c?"),
            Ok(vec![A, META_ASTERISK, B, META_PLUS, C, META_QUERY])
        );
        assert_eq!(
            parse(b"a*?b+?c??"),
            Ok(vec![
                A,
                META_ASTERISK_QUERY,
                B,
                META_PLUS_QUERY,
                C,
                META_QUERY_QUERY
            ])
        );
        assert_eq!(
            parse(b"a*+b++c?+"),
            Ok(vec![
                A,
                META_ASTERISK_PLUS,
                B,
                META_PLUS_PLUS,
                C,
                META_QUERY_PLUS
            ])
        );
        assert_eq!(parse(b".*"), Ok(vec![META_DOT, META_ASTERISK]));
        assert_eq!(parse(b"\\d+"), Ok(vec![esc(ESC_d), META_PLUS]));
    }

    #[test]
    fn counted_repeats_have_two_numbers() {
        assert_eq!(parse(b"a{2}"), Ok(vec![A, META_MINMAX, 2, 2]));
        assert_eq!(
            parse(b"a{2,}"),
            Ok(vec![A, META_MINMAX, 2, REPEAT_UNLIMITED])
        );
        assert_eq!(parse(b"a{,3}"), Ok(vec![A, META_MINMAX, 0, 3]));
        assert_eq!(parse(b"a{ 2 , 3 }b"), Ok(vec![A, META_MINMAX, 2, 3, B]));
        assert_eq!(parse(b"a{2,3}?"), Ok(vec![A, META_MINMAX_QUERY, 2, 3]));
        assert_eq!(parse(b"a{2,3}+"), Ok(vec![A, META_MINMAX_PLUS, 2, 3]));
        // What is no quantifier is text.
        assert_eq!(parse(b"a{x}"), Ok(chars(b"a{x}")));
        assert_eq!(parse(b"{2"), Ok(chars(b"{2")));
        assert_eq!(parse(b"a{,}"), Ok(chars(b"a{,}")));
        // A brace that is text can be repeated.
        assert_eq!(parse(b"{+"), Ok(vec![u32::from(b'{'), META_PLUS]));
    }

    #[test]
    fn quantifier_needs_a_repeatable_item() {
        assert_eq!(parse(b"*a"), Err((ERR9, 1)));
        assert_eq!(parse(b"a**"), Err((ERR9, 3)));
        assert_eq!(parse(b"a+*"), Err((ERR9, 3)));
        assert_eq!(parse(b"a*?+"), Err((ERR9, 4)));
        assert_eq!(parse(b"a{2}{3}"), Err((ERR9, 7)));
        assert_eq!(parse(b"{2}"), Err((ERR9, 3)));
        assert_eq!(parse(b"^*"), Err((ERR9, 2)));
        assert_eq!(parse(b"a|*"), Err((ERR9, 3)));
        assert_eq!(parse(b"\\b+"), Err((ERR9, 3)));
        assert_eq!(parse(b"\\A?"), Err((ERR9, 3)));
        assert_eq!(parse(b"a{65536}"), Err((ERR5, 7)));
        assert_eq!(parse(b"a{3,2}"), Err((ERR4, 5)));
    }

    #[test]
    fn escapes_become_literals_or_escape_codes() {
        assert_eq!(parse(b"\\n\\x41\\*"), Ok(vec![0x0a, 0x41, u32::from(b'*')]));
        assert_eq!(
            parse(b"\\d\\D\\s\\S\\w\\W"),
            Ok(vec![
                esc(ESC_d),
                esc(ESC_D),
                esc(ESC_s),
                esc(ESC_S),
                esc(ESC_w),
                esc(ESC_W)
            ])
        );
        assert_eq!(
            parse(b"\\A\\G\\K\\B\\b\\Z\\z"),
            Ok(vec![
                esc(ESC_A),
                esc(ESC_G),
                esc(ESC_K),
                esc(ESC_B),
                esc(ESC_b),
                esc(ESC_Z),
                esc(ESC_z)
            ])
        );
        assert_eq!(
            parse(b"\\N\\R\\H\\h\\V\\v\\X\\C"),
            Ok(vec![
                esc(ESC_N),
                esc(ESC_R),
                esc(ESC_H),
                esc(ESC_h),
                esc(ESC_V),
                esc(ESC_v),
                esc(ESC_X),
                esc(ESC_C)
            ])
        );
        assert_eq!(parse(b"\\N{2}"), Ok(vec![esc(ESC_N), META_MINMAX, 2, 2]));
        assert_eq!(parse(b"\\C*"), Ok(vec![esc(ESC_C), META_ASTERISK]));
    }

    #[test]
    fn escape_errors_are_reported_after_the_escape() {
        assert_eq!(parse(b"abc\\"), Err((ERR1, 4)));
        assert_eq!(parse(b"a\\j"), Err((ERR3, 3)));
        assert_eq!(parse(b"\\x{41"), Err((ERR67, 5)));
        assert_eq!(parse(b"\\c"), Err((ERR2, 2)));
        assert_eq!(parse(b"\\g"), Err((ERR57, 2)));
        assert_eq!(parse(b"\\gx"), Err((ERR57, 2)));
        assert_eq!(parse(b"\\k"), Err((ERR69, 2)));
        assert_eq!(parse(b"\\kx"), Err((ERR69, 2)));
        assert_eq!(
            parse_with(b"a\\C", PCRE2_NEVER_BACKSLASH_C, 0),
            Err((ERR83, 3))
        );
    }

    #[test]
    fn bad_escape_can_be_taken_as_a_literal() {
        let literal = PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL;
        assert_eq!(parse_with(b"a\\j", 0, literal), Ok(chars(b"aj")));
        assert_eq!(parse_with(b"abc\\", 0, literal), Ok(chars(b"abc\\")));
        assert_eq!(parse_with(b"\\x{41", 0, literal), Ok(chars(b"x{41")));
        assert_eq!(parse_with(b"\\kx", 0, literal), Ok(chars(b"kx")));
        assert_eq!(
            parse_with(b"\\C", PCRE2_NEVER_BACKSLASH_C, literal),
            Ok(chars(b"C"))
        );
        // The letter can then be repeated.
        assert_eq!(
            parse_with(b"\\j+", 0, literal),
            Ok(vec![u32::from(b'j'), META_PLUS])
        );
    }

    #[test]
    fn back_references_keep_their_offsets() {
        let mut cb = block(b"a\\1\\2\\1", LF);
        parse_regex(0, 0, 0, &mut cb).unwrap();
        assert_eq!(
            cb.parsed_pattern,
            [
                A,
                META_BACKREF | 1,
                META_BACKREF | 2,
                META_BACKREF | 1,
                META_END
            ]
        );
        // The offset of the first reference to each small group is kept.
        assert_eq!(cb.small_ref_offset[1], 3);
        assert_eq!(cb.small_ref_offset[2], 5);
        assert_eq!(cb.small_ref_offset[3], PCRE2_UNSET);

        // A reference to a group from 10 on has its offset next to it.
        assert_eq!(
            parse(b"\\g{12}+"),
            Ok(vec![META_BACKREF | 12, 0, 6, META_PLUS])
        );
        assert_eq!(parse(b"\\81"), Ok(vec![META_BACKREF | 81, 0, 3]));
        // Without that many groups, more digits are an octal number.
        assert_eq!(parse(b"\\12"), Ok(vec![0x0a]));
        assert_eq!(parse(b"\\1*"), Ok(vec![META_BACKREF | 1, META_ASTERISK]));
    }

    #[test]
    fn property_escapes_are_noted_before_they_are_refused() {
        let mut cb = block(b"\\X", LF);
        parse_regex(0, 0, 0, &mut cb).unwrap();
        assert_eq!(cb.external_flags, PCRE2_HASBKPORX);
        assert_eq!(cb.parsed_pattern, [esc(ESC_X), META_END]);
    }

    #[test]
    fn quoted_text_is_literal() {
        assert_eq!(
            parse(b"\\Qa*b\\E+"),
            Ok(vec![A, u32::from(b'*'), B, META_PLUS])
        );
        assert_eq!(parse(b"\\Q\\d(\\"), Ok(chars(b"\\d(\\")));
        assert_eq!(parse(b"a\\Q\\E+"), Ok(vec![A, META_PLUS]));
        assert_eq!(parse(b"a\\E+"), Ok(vec![A, META_PLUS]));
        assert_eq!(parse(b"\\Qab\\E\\Q\\Ec"), Ok(vec![A, B, C]));
        // A quantifier with its modifier may be split by a quote.
        assert_eq!(parse(b"a+\\Q\\E?"), Ok(vec![A, META_PLUS_QUERY]));
        assert_eq!(parse(b"\\Q*\\E*"), Ok(vec![u32::from(b'*'), META_ASTERISK]));
    }

    #[test]
    fn extended_mode_skips_white_space_and_comments() {
        let extended = PCRE2_EXTENDED;
        assert_eq!(
            parse_with(b" a\tb\n\x0b\x0c\rc ", extended, 0),
            Ok(vec![A, B, C])
        );
        assert_eq!(parse_with(b"a # one\nb#two", extended, 0), Ok(vec![A, B]));
        assert_eq!(parse_with(b"a\\ b\\#", extended, 0), Ok(chars(b"a b#")));
        // White space between an item and its quantifier, and inside it.
        assert_eq!(
            parse_with(b"a + ?", extended, 0),
            Ok(vec![A, META_PLUS_QUERY])
        );
        assert_eq!(parse_with(b"a\x85b", extended, 0), Ok(vec![A, B]));
        assert_eq!(
            parse_with("a\u{200e}\u{2028}b".as_bytes(), extended | PCRE2_UTF, 0),
            Ok(vec![A, B])
        );
        // The longer form of the option implies the short one.
        assert_eq!(parse_with(b"a b", PCRE2_EXTENDED_MORE, 0), Ok(vec![A, B]));
        assert_eq!(parse(b"a b"), Ok(chars(b"a b")));
    }

    #[test]
    fn comment_in_extended_mode_ends_at_the_newline_of_the_pattern() {
        let parse_nl = |pattern: &[u8], newline| {
            let mut cb = block(pattern, newline);
            parse_regex(0, PCRE2_EXTENDED, 0, &mut cb).unwrap();
            cb.parsed_pattern
        };
        let crlf = Newline {
            nltype: NLTYPE_FIXED,
            nllen: 2,
            nl: *b"\r\n",
        };
        let any = Newline {
            nltype: NLTYPE_ANY,
            nllen: 0,
            nl: [0, 0],
        };
        // With CRLF a lone LF does not end the comment.
        assert_eq!(parse_nl(b"a#x\nb\r\nc", crlf), [A, C, META_END]);
        assert_eq!(parse_nl(b"a#x\nb\r\nc", LF), [A, B, C, META_END]);
        assert_eq!(parse_nl(b"a#x\x0bb", any), [A, B, META_END]);
        assert_eq!(parse_nl(b"a#x\r\nb", any), [A, B, META_END]);
    }

    #[test]
    fn bracketed_comments_are_skipped() {
        assert_eq!(parse(b"a(?#x)b"), Ok(vec![A, B]));
        assert_eq!(parse(b"a(?#)+"), Ok(vec![A, META_PLUS]));
        assert_eq!(parse(b"a+(?#x)?"), Ok(vec![A, META_PLUS_QUERY]));
        assert_eq!(parse(b"(?#(a|b]*"), Err((ERR18, 9)));
        assert_eq!(parse(b"a(?#"), Err((ERR18, 4)));
    }

    #[test]
    fn unmatched_closing_parenthesis_is_an_error() {
        assert_eq!(parse(b"a)"), Err((ERR22, 2)));
        assert_eq!(parse(b")"), Err((ERR22, 1)));
    }

    #[test]
    fn literal_pattern_has_no_special_characters() {
        assert_eq!(parse_with(b"a*(\\", PCRE2_LITERAL, 0), Ok(chars(b"a*(\\")));
        assert_eq!(parse_with(b"", PCRE2_LITERAL, 0), Ok(vec![]));
    }

    #[test]
    fn automatic_callouts_surround_every_item() {
        let callout = |offset, length| [META_CALLOUT_NUMBER, offset, length, 255];
        let mut expected = Vec::new();
        expected.extend(callout(0, 1));
        expected.push(A);
        expected.extend(callout(1, 2));
        expected.extend([B, META_PLUS]);
        expected.extend(callout(3, 0));
        assert_eq!(parse_with(b"ab+", PCRE2_AUTO_CALLOUT, 0), Ok(expected));

        // What adds nothing gets no callout of its own.
        let mut expected = Vec::new();
        expected.extend(callout(4, 1));
        expected.push(A);
        expected.extend(callout(5, 0));
        assert_eq!(parse_with(b"\\Q\\Ea", PCRE2_AUTO_CALLOUT, 0), Ok(expected));

        let mut expected = Vec::new();
        expected.extend(callout(0, 1));
        expected.push(A);
        expected.extend(callout(1, 0));
        assert_eq!(
            parse_with(b"a", PCRE2_AUTO_CALLOUT | PCRE2_LITERAL, 0),
            Ok(expected)
        );
        assert_eq!(
            parse_with(b"", PCRE2_AUTO_CALLOUT, 0),
            Ok(callout(0, 0).to_vec())
        );
    }

    #[test]
    fn line_and_word_matching_wrap_the_pattern() {
        assert_eq!(
            parse_with(b"a", 0, PCRE2_EXTRA_MATCH_LINE),
            Ok(vec![
                META_CIRCUMFLEX,
                META_NOCAPTURE,
                A,
                META_KET,
                META_DOLLAR
            ])
        );
        assert_eq!(
            parse_with(b"a", 0, PCRE2_EXTRA_MATCH_WORD),
            Ok(vec![esc(ESC_b), META_NOCAPTURE, A, META_KET, esc(ESC_b)])
        );
        // Line matching wins when both are given.
        assert_eq!(
            parse_with(b"", 0, PCRE2_EXTRA_MATCH_LINE | PCRE2_EXTRA_MATCH_WORD),
            Ok(vec![META_CIRCUMFLEX, META_NOCAPTURE, META_KET, META_DOLLAR])
        );
    }

    #[test]
    fn absent_constructs_are_reported_as_such() {
        for pattern in [
            &b"a[b]"[..],
            b"(a)",
            b"a(?:b)",
            b"(*MARK:x)",
            b"\\p{L}",
            b"\\PL",
            b"\\k{name}",
            b"\\g<1>",
        ] {
            assert_eq!(parse(pattern).unwrap_err().0, ERROR_NOT_IMPLEMENTED);
        }
        // With UCP the class escapes stand for properties.
        assert_eq!(
            parse_with(b"\\d", PCRE2_UCP, 0).unwrap_err().0,
            ERROR_NOT_IMPLEMENTED
        );
        assert_eq!(
            parse_with(b"\\d", PCRE2_UCP, PCRE2_EXTRA_ASCII_BSD),
            Ok(vec![esc(ESC_d)])
        );
        assert_eq!(
            parse_with(
                b"\\s\\W",
                PCRE2_UCP,
                PCRE2_EXTRA_ASCII_BSS | PCRE2_EXTRA_ASCII_BSW
            ),
            Ok(vec![esc(ESC_s), esc(ESC_W)])
        );
        // An error before the absent construct is reported.
        assert_eq!(parse(b"*(a)"), Err((ERR9, 1)));
    }

    #[test]
    fn quoted_literal_resets_the_quantifier_state() {
        assert_eq!(parse(b"a+\\Qb\\E?"), Ok(vec![A, META_PLUS, B, META_QUERY]));
    }

    #[test]
    fn comment_may_stand_between_an_item_and_its_quantifier() {
        assert_eq!(
            parse_with(b"a#c\n+", PCRE2_EXTENDED, 0),
            Ok(vec![A, META_PLUS])
        );
    }

    #[test]
    fn all_pattern_white_space_of_unicode_is_skipped() {
        let options = PCRE2_EXTENDED | PCRE2_UTF;
        for space in ["\u{200e}", "\u{200f}", "\u{2028}", "\u{2029}", "\u{85}"] {
            let pattern = format!("a{space}b");
            assert_eq!(parse_with(pattern.as_bytes(), options, 0), Ok(vec![A, B]));
        }
        assert_eq!(
            parse_with("a\u{2030}b".as_bytes(), options, 0),
            Ok(vec![A, 0x2030, B])
        );
    }

    #[test]
    fn comment_passes_over_whole_characters_in_utf_mode() {
        // The second byte of U+0145 is the byte of NEL, which must not end
        // the comment.
        let pattern = "a#\u{145}b\nc".as_bytes();
        let mut cb = block(
            pattern,
            Newline {
                nltype: NLTYPE_ANY,
                nllen: 0,
                nl: [0, 0],
            },
        );
        parse_regex(0, PCRE2_EXTENDED | PCRE2_UTF, 0, &mut cb).unwrap();
        assert_eq!(cb.parsed_pattern, [A, C, META_END]);
    }

    #[test]
    fn braced_javascript_escape_that_is_none_gives_two_literals() {
        let extra = PCRE2_EXTRA_ALT_BSUX;
        assert_eq!(parse_with(b"\\u{ 12}", 0, extra), Ok(chars(b"u{ 12}")));
        assert_eq!(
            parse_with(b"\\u{+", 0, extra),
            Ok(vec![u32::from(b'u'), u32::from(b'{'), META_PLUS])
        );
    }

    #[test]
    fn each_ascii_option_keeps_its_own_escape() {
        let refused = |pattern: &[u8], xoptions| {
            parse_with(pattern, PCRE2_UCP, xoptions).is_err_and(|e| e.0 == ERROR_NOT_IMPLEMENTED)
        };
        assert!(refused(b"\\s", PCRE2_EXTRA_ASCII_BSW));
        assert!(refused(b"\\w", PCRE2_EXTRA_ASCII_BSS));
        assert!(refused(
            b"\\d",
            PCRE2_EXTRA_ASCII_BSS | PCRE2_EXTRA_ASCII_BSW
        ));
        assert!(!refused(b"\\w", PCRE2_EXTRA_ASCII_BSW));
        assert!(!refused(b"\\S", PCRE2_EXTRA_ASCII_BSS));
    }

    #[test]
    fn invalid_escape_as_a_literal_reads_one_character() {
        assert_eq!(
            parse_with(
                "\\jé".as_bytes(),
                PCRE2_UTF,
                PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL
            ),
            Ok(vec![u32::from(b'j'), 0xe9])
        );
    }

    #[test]
    fn automatic_callouts_cover_quoted_text_and_literal_braces() {
        let callout = |offset, length| [META_CALLOUT_NUMBER, offset, length, 255];
        let mut expected = Vec::new();
        expected.extend(callout(2, 1));
        expected.push(A);
        expected.extend(callout(3, 3));
        expected.push(B);
        expected.extend(callout(6, 0));
        assert_eq!(parse_with(b"\\Qab\\E", PCRE2_AUTO_CALLOUT, 0), Ok(expected));

        let mut expected = Vec::new();
        expected.extend(callout(0, 1));
        expected.push(A);
        expected.extend(callout(1, 1));
        expected.push(u32::from(b'{'));
        expected.extend(callout(2, 1));
        expected.push(u32::from(b'x'));
        expected.extend(callout(3, 0));
        assert_eq!(parse_with(b"a{x", PCRE2_AUTO_CALLOUT, 0), Ok(expected));
    }

    #[test]
    fn automatic_callout_is_reused_when_nothing_follows_it() {
        let mut cb = block(b"", LF);
        let mut parser = new_parser(0, PCRE2_AUTO_CALLOUT, 0, &mut cb);
        parser.manage_callouts(3);
        parser.manage_callouts(5);
        assert_eq!(parser.parsed, [META_CALLOUT_NUMBER, 5, 2, 255]);
        // An item in between asks for a new callout.
        parser.parsed.push(A);
        parser.manage_callouts(6);
        assert_eq!(
            parser.parsed,
            [
                META_CALLOUT_NUMBER,
                5,
                1,
                255,
                A,
                META_CALLOUT_NUMBER,
                6,
                0,
                255
            ]
        );

        // Without automatic callouts nothing is added.
        let mut cb = block(b"", LF);
        let mut parser = new_parser(0, 0, 0, &mut cb);
        parser.manage_callouts(3);
        assert!(parser.parsed.is_empty());
    }
}
