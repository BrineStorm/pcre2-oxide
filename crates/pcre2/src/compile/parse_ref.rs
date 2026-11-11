//! References to groups by name and calls of groups as subroutines. After
//! the parts of `parse_regex()` in pcre2_compile.c that deal with them.

use super::errors::*;
use super::escape::{read_number, ESC_g, ESC_k, Number, MAX_GROUP_NUMBER};
use super::meta::*;
use super::parse::Parser;
use crate::internal::ERROR_NOT_IMPLEMENTED;
use crate::utf::forward_char;

impl Parser<'_, '_> {
    /// Handles \g and \k that `check_escape()` leaves to the parser. The
    /// position is after the letter, and `after_backslash` is the position
    /// after the backslash.
    ///
    /// \k is a back reference by name. \g with braces is one as well. \g
    /// with angle brackets or apostrophes is a call of a group by number or
    /// by name, which takes no arguments.
    pub(super) fn reference_escape(
        &mut self,
        escape: i32,
        after_backslash: usize,
    ) -> Result<(), i32> {
        let pattern = self.pattern;
        let terminator = match pattern.get(self.ptr) {
            Some(b'{') => b'}',
            Some(b'<') => b'>',
            Some(b'\'') => b'\'',
            _ => {
                let code = if escape == ESC_g { ERR57 } else { ERR69 };
                return self.escape_failed(after_backslash, code);
            }
        };

        // \g without braces may be a call by number.
        if escape == ESC_g && terminator != b'}' {
            let mut p = self.ptr + 1;
            let bracount = self.cb.bracount as i32;
            match read_number(pattern, &mut p, bracount, MAX_GROUP_NUMBER, ERR61) {
                Number::Found(number) => {
                    if pattern.get(p) != Some(&terminator) {
                        self.ptr = p;
                        return self.escape_failed(after_backslash, ERR119);
                    }
                    self.ptr = p + 1;
                    self.parsed.push(META_RECURSE | number as u32);
                    self.put_offset(self.ptr);
                    self.okquantifier = true;
                    return Ok(());
                }
                Number::Error(code) => return self.escape_failed(after_backslash, code),
                Number::NotFound => {}
            }
        }

        // Spaces and tabs are allowed inside braces, as in Perl.
        let (name, length) = match self.read_name(terminator) {
            Ok(found) => found,
            // An absent part of the port is no bad escape.
            Err(ERROR_NOT_IMPLEMENTED) => return Err(ERROR_NOT_IMPLEMENTED),
            Err(code) => return self.escape_failed(after_backslash, code),
        };
        let meta = if escape == ESC_k || terminator == b'}' {
            META_BACKREF_BYNAME
        } else {
            META_RECURSE_BYNAME
        };
        self.by_name_item(meta, name, length);
        Ok(())
    }

    /// Adds a reference or a call by name, with the length and the offset
    /// of the name.
    fn by_name_item(&mut self, meta: u32, name: usize, length: usize) {
        self.parsed.push(meta);
        self.parsed.push(length as u32);
        self.put_offset(name);
        self.okquantifier = true;
    }

    /// Handles the items of Python that start with `(?P`, `case CHAR_P` of
    /// the original. The position is at the letter, and `thisptr` is the
    /// position of the parenthesis.
    pub(super) fn python_item(&mut self, thisptr: usize) -> Result<(), i32> {
        let pattern = self.pattern;
        self.ptr += 1;
        match pattern.get(self.ptr) {
            None => Err(ERR14),
            // (?P<name> is (?<name>, a group with a name. These are absent
            // so far.
            Some(b'<') => self.absent(thisptr),
            // (?P>name) is (?&name).
            Some(b'>') => self.recurse_by_name(),
            // (?P=name) is \k<name>.
            Some(b'=') => {
                let (name, length) = self.read_name(b')')?;
                self.by_name_item(META_BACKREF_BYNAME, name, length);
                Ok(())
            }
            Some(_) => {
                self.ptr = forward_char(pattern, self.ptr + 1, self.utf);
                Err(ERR41)
            }
        }
    }

    /// Handles `(?R`, a call of the whole pattern. The position is at the
    /// letter.
    pub(super) fn recurse_pattern(&mut self) -> Result<(), i32> {
        self.ptr += 1;
        if !matches!(self.pattern.get(self.ptr), Some(b')' | b'(')) {
            return Err(ERR58);
        }
        self.set_recursion(0)
    }

    /// Handles `(?+`, which must start a relative number. The position is
    /// at the sign.
    pub(super) fn recurse_forward(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        match pattern.get(self.ptr + 1) {
            None => {
                self.ptr += 1;
                Err(ERR14)
            }
            Some(next) if !next.is_ascii_digit() => {
                self.ptr = forward_char(pattern, self.ptr + 2, self.utf);
                Err(ERR29)
            }
            Some(_) => self.recurse_by_number(),
        }
    }

    /// Handles a call of a group by number, such as `(?1)`, `(?+1)` or
    /// `(?-1)`, `RECURSION_BYNUMBER` of the original. The position is at
    /// the sign or at the first digit. A number with a sign is relative to
    /// the count of groups so far. `(?0)` calls the whole pattern.
    pub(super) fn recurse_by_number(&mut self) -> Result<(), i32> {
        let pattern = self.pattern;
        let allow_sign = match pattern.get(self.ptr) {
            Some(first) if first.is_ascii_digit() => -1,
            _ => self.cb.bracount as i32,
        };
        match read_number(pattern, &mut self.ptr, allow_sign, MAX_GROUP_NUMBER, ERR61) {
            Number::Found(number) => self.set_recursion(number as u32),
            Number::Error(code) => Err(code),
            // The callers have seen a digit.
            Number::NotFound => Err(ERR89),
        }
    }

    /// Adds a call by number, `SET_RECURSION` of the original. The position
    /// is after the number.
    fn set_recursion(&mut self, number: u32) -> Result<(), i32> {
        self.parsed.push(META_RECURSE | number);
        self.recursion_arguments(self.ptr)
    }

    /// Handles a call of a group by name, `(?&name)` or `(?P>name)`,
    /// `RECURSE_BY_NAME` of the original. The position is at the character
    /// before the name.
    pub(super) fn recurse_by_name(&mut self) -> Result<(), i32> {
        let (name, length) = self.read_name(0)?;
        self.parsed.push(META_RECURSE_BYNAME);
        self.parsed.push(length as u32);
        self.recursion_arguments(name)
    }

    /// Ends a call in parentheses, `READ_RECURSION_ARGUMENTS` of the
    /// original. The offset is kept for the message about a group that does
    /// not exist. A list of groups whose values the call gives back may
    /// follow, and then the closing parenthesis.
    fn recursion_arguments(&mut self, offset: usize) -> Result<(), i32> {
        self.put_offset(offset);
        self.okquantifier = true;
        if self.pattern.get(self.ptr) == Some(&b'(') {
            self.parse_capture_list(offset)?;
        }
        if self.pattern.get(self.ptr) != Some(&b')') {
            return Err(ERR14);
        }
        self.ptr += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_support::*;
    use super::*;
    use crate::consts::*;

    const KET: u32 = META_KET;
    const BYNAME: u32 = META_RECURSE_BYNAME;
    const BACKREF: u32 = META_BACKREF_BYNAME;
    const NUMBER: u32 = META_CAPTURE_NUMBER;

    fn literal(pattern: &[u8]) -> Result<Vec<u32>, (i32, usize)> {
        parse_with(pattern, 0, PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL)
    }

    #[test]
    fn calls_by_number_keep_the_offset_after_the_number() {
        assert_eq!(parse(b"(?R)"), Ok(vec![META_RECURSE, 0, 3]));
        assert_eq!(parse(b"(?0)"), Ok(vec![META_RECURSE, 0, 3]));
        assert_eq!(parse(b"(?1)a"), Ok(vec![META_RECURSE | 1, 0, 3, A]));
        assert_eq!(parse(b"a(?12)"), Ok(vec![A, META_RECURSE | 12, 0, 5]));
        assert_eq!(parse(b"(?65535)"), Ok(vec![META_RECURSE | 65535, 0, 7]));
    }

    #[test]
    fn calls_by_relative_number_count_from_the_groups_so_far() {
        assert_eq!(
            parse(b"()(?-1)"),
            Ok(vec![META_CAPTURE | 1, KET, META_RECURSE | 1, 0, 6])
        );
        assert_eq!(
            parse(b"()(?+1)()"),
            Ok(vec![
                META_CAPTURE | 1,
                KET,
                META_RECURSE | 2,
                0,
                6,
                META_CAPTURE | 2,
                KET
            ])
        );
        assert_eq!(parse(b"(?+2)"), Ok(vec![META_RECURSE | 2, 0, 4]));
        assert_eq!(parse(b"(?-1)"), Err((ERR15, 4)));
        assert_eq!(parse(b"()(?-2)"), Err((ERR15, 6)));
        assert_eq!(parse(b"(?+0)"), Err((ERR26, 4)));
        assert_eq!(parse(b"()(?-0)"), Err((ERR26, 6)));
    }

    #[test]
    fn malformed_calls_by_number_are_errors() {
        // Cases of testinput2.
        assert_eq!(parse(b"(?+-a)"), Err((ERR29, 4)));
        assert_eq!(parse(b"(?R-:(?<"), Err((ERR58, 3)));
        assert_eq!(parse(b"(?1(1,0))()"), Err((ERR15, 7)));
        assert_eq!(parse(b"(?1("), Err((ERR117, 4)));
        assert_eq!(parse(b"(?R(1,"), Err((ERR117, 6)));
        // Other cases.
        assert_eq!(parse(b"(?R"), Err((ERR58, 3)));
        assert_eq!(parse(b"(?+"), Err((ERR14, 3)));
        assert_eq!(parse(b"(?+)"), Err((ERR29, 4)));
        assert_eq!(parse_with(b"(?+\xc3\xa9)", PCRE2_UTF, 0), Err((ERR29, 5)));
        assert_eq!(parse(b"(?1"), Err((ERR14, 3)));
        assert_eq!(parse(b"(?1a)"), Err((ERR14, 3)));
        assert_eq!(parse(b"(?-1"), Err((ERR15, 4)));
        assert_eq!(parse(b"()(?-1"), Err((ERR14, 6)));
        assert_eq!(parse(b"(?65536)"), Err((ERR61, 7)));
        assert_eq!(parse(b"(?1(2)"), Err((ERR14, 6)));
        assert_eq!(parse(b"(?1(2)a)"), Err((ERR14, 6)));
    }

    #[test]
    fn calls_can_give_back_the_values_of_groups() {
        // The offsets in the list go on from the offset of the call.
        assert_eq!(
            parse(b"(?R(1))"),
            Ok(vec![META_RECURSE, 0, 3, NUMBER | 1, 1])
        );
        assert_eq!(
            parse(b"(?2(1,<ab>))()()"),
            Ok(vec![
                META_RECURSE | 2,
                0,
                3,
                NUMBER | 1,
                1,
                META_CAPTURE_NAME | 3,
                2,
                META_CAPTURE | 1,
                KET,
                META_CAPTURE | 2,
                KET
            ])
        );
        assert_eq!(
            parse(b"(?&n(+1))"),
            Ok(vec![BYNAME, 1, 0, 3, NUMBER | 2, 1])
        );
    }

    #[test]
    fn calls_by_name_keep_the_place_and_the_length_of_the_name() {
        assert_eq!(parse(b"(?&name)"), Ok(vec![BYNAME, 4, 0, 3]));
        assert_eq!(parse(b"a(?P>n_1)b"), Ok(vec![A, BYNAME, 3, 0, 5, B]));
        // Cases of testinput2.
        assert_eq!(parse(b"(?<a>)(?&)").unwrap_err().0, ERROR_NOT_IMPLEMENTED);
        assert_eq!(parse(b"(?&)"), Err((ERR62, 3)));
        assert_eq!(parse(b"(?P>)"), Err((ERR62, 4)));
        // Other cases.
        assert_eq!(parse(b"(?&1a)"), Err((ERR44, 4)));
        assert_eq!(parse(b"(?&a"), Err((ERR14, 4)));
        assert_eq!(parse(b"(?&a-b)"), Err((ERR14, 4)));
        assert_eq!(parse(b"(?&"), Err((ERR62, 3)));
    }

    #[test]
    fn back_reference_of_python_ends_at_the_parenthesis() {
        assert_eq!(parse(b"(?P=name)a"), Ok(vec![BACKREF, 4, 0, 4, A]));
        // Cases of testinput2.
        assert_eq!(parse(b"(?P=)"), Err((ERR62, 4)));
        assert_eq!(parse(b"(?P'abc'x)(?P<xyz>y)"), Err((ERR41, 4)));
        // Other cases.
        assert_eq!(parse(b"(?P=name"), Err((ERR42, 8)));
        assert_eq!(parse(b"(?P=a b)"), Err((ERR42, 5)));
        assert_eq!(parse(b"(?P=1)"), Err((ERR44, 5)));
        assert_eq!(parse(b"(?P"), Err((ERR14, 3)));
        assert_eq!(parse(b"(?P)"), Err((ERR41, 4)));
        assert_eq!(parse_with(b"(?P\xc3\xa9)", PCRE2_UTF, 0), Err((ERR41, 5)));
    }

    #[test]
    fn escapes_with_names_are_references_or_calls() {
        assert_eq!(parse(b"\\k<name>"), Ok(vec![BACKREF, 4, 0, 3]));
        assert_eq!(parse(b"\\k'ab'c"), Ok(vec![BACKREF, 2, 0, 3, C]));
        assert_eq!(parse(b"\\k{ab}"), Ok(vec![BACKREF, 2, 0, 3]));
        assert_eq!(parse(b"\\g{ab}"), Ok(vec![BACKREF, 2, 0, 3]));
        assert_eq!(parse(b"a\\g<ab>"), Ok(vec![A, BYNAME, 2, 0, 4]));
        assert_eq!(parse(b"\\g'ab'"), Ok(vec![BYNAME, 2, 0, 3]));
        // Blanks are allowed inside braces only.
        assert_eq!(parse(b"\\k{ ab\t}"), Ok(vec![BACKREF, 2, 0, 4]));
        assert_eq!(parse(b"\\g{  ab }"), Ok(vec![BACKREF, 2, 0, 5]));
        assert_eq!(parse(b"\\k< ab>"), Err((ERR62, 3)));
        assert_eq!(parse(b"\\g<ab >"), Err((ERR42, 5)));
    }

    #[test]
    fn escape_with_a_number_in_brackets_is_a_call() {
        assert_eq!(parse(b"\\g<1>"), Ok(vec![META_RECURSE | 1, 0, 5]));
        assert_eq!(parse(b"\\g'12'a"), Ok(vec![META_RECURSE | 12, 0, 6, A]));
        assert_eq!(parse(b"\\g<0>"), Ok(vec![META_RECURSE, 0, 5]));
        assert_eq!(
            parse(b"()\\g<-1>"),
            Ok(vec![META_CAPTURE | 1, KET, META_RECURSE | 1, 0, 8])
        );
        assert_eq!(
            parse(b"\\g<+1>()"),
            Ok(vec![META_RECURSE | 1, 0, 6, META_CAPTURE | 1, KET])
        );
        // A call of this form takes no list of groups.
        assert_eq!(
            parse(b"\\g<1>(2)"),
            Ok(vec![
                META_RECURSE | 1,
                0,
                5,
                META_CAPTURE | 1,
                u32::from(b'2'),
                KET
            ])
        );
        // \k has no numbers.
        assert_eq!(parse(b"\\k<1>"), Err((ERR44, 4)));
    }

    #[test]
    fn malformed_escapes_with_names_are_errors() {
        // Cases of testinput2.
        assert_eq!(parse(b"^(a)\\g"), Err((ERR57, 6)));
        assert_eq!(parse(b"\\g{A"), Err((ERR42, 4)));
        assert_eq!(parse(b"\\k''"), Err((ERR62, 3)));
        assert_eq!(parse(b"\\k<>"), Err((ERR62, 3)));
        assert_eq!(parse(b"\\k{}"), Err((ERR62, 3)));
        assert_eq!(parse(b"\\k"), Err((ERR69, 2)));
        assert_eq!(parse(b"\\kabc"), Err((ERR69, 2)));
        assert_eq!(parse(b"(^(a|b\\g<-1'c))"), Err((ERR119, 11)));
        assert_eq!(parse(b"\\g'3gh'"), Err((ERR119, 4)));
        assert_eq!(parse(b"\\g<5fg>"), Err((ERR119, 4)));
        // Other cases.
        assert_eq!(parse(b"\\g<1"), Err((ERR119, 4)));
        assert_eq!(parse(b"\\g<a"), Err((ERR42, 4)));
        assert_eq!(parse(b"\\gx"), Err((ERR57, 2)));
        // The error of a number leaves the position at the bracket.
        assert_eq!(parse(b"\\g<65536>"), Err((ERR61, 2)));
        assert_eq!(parse(b"\\g<-1>"), Err((ERR15, 2)));
        assert_eq!(parse(b"\\g'+0'"), Err((ERR26, 2)));
    }

    #[test]
    fn malformed_escape_with_a_name_can_be_a_literal() {
        let g = u32::from(b'g');
        let k = u32::from(b'k');
        assert_eq!(literal(b"\\kab"), Ok(vec![k, A, B]));
        assert_eq!(literal(b"\\g"), Ok(vec![g]));
        assert_eq!(
            literal(b"\\g<1a>"),
            Ok([&[g][..], &chars(b"<1a>")].concat())
        );
        assert_eq!(
            literal(b"\\g<65536>b"),
            Ok([&[g][..], &chars(b"<65536>b")].concat())
        );
        assert_eq!(literal(b"\\k<a"), Ok(vec![k, u32::from(b'<'), A]));
        assert_eq!(
            literal(b"\\k{}"),
            Ok(vec![k, u32::from(b'{'), u32::from(b'}')])
        );
        // A good one stays what it is.
        assert_eq!(literal(b"\\k<a>"), Ok(vec![BACKREF, 1, 0, 3]));
    }

    #[test]
    fn references_and_calls_can_be_quantified() {
        assert_eq!(parse(b"(?1)+"), Ok(vec![META_RECURSE | 1, 0, 3, META_PLUS]));
        assert_eq!(parse(b"(?&a)?"), Ok(vec![BYNAME, 1, 0, 3, META_QUERY]));
        assert_eq!(parse(b"(?P=a)*"), Ok(vec![BACKREF, 1, 0, 4, META_ASTERISK]));
        assert_eq!(parse(b"\\k<a>+"), Ok(vec![BACKREF, 1, 0, 3, META_PLUS]));
        assert_eq!(
            parse(b"\\g<1>{2}"),
            Ok(vec![META_RECURSE | 1, 0, 5, META_MINMAX, 2, 2])
        );
    }

    #[test]
    fn names_in_utf_mode_are_absent_so_far() {
        for pattern in [&b"\\k<a>"[..], b"\\g{a}", b"(?&a)", b"(?P=a)", b"(?P>a)"] {
            for xoptions in [0, PCRE2_EXTRA_BAD_ESCAPE_IS_LITERAL] {
                assert_eq!(
                    parse_with(pattern, PCRE2_UTF, xoptions).unwrap_err().0,
                    ERROR_NOT_IMPLEMENTED,
                    "{pattern:?}"
                );
            }
        }
        // Calls by number have no names.
        assert_eq!(
            parse_with(b"\\g<1>", PCRE2_UTF, 0),
            Ok(vec![META_RECURSE | 1, 0, 5])
        );
    }

    #[test]
    fn literal_escape_is_read_again_from_its_letter() {
        let g = u32::from(b'g');
        // \g{name arrives from the escape reader as \k.
        assert_eq!(literal(b"\\g{a"), Ok(vec![g, u32::from(b'{'), A]));
        assert_eq!(literal(b"\\g<-1>"), Ok(chars(b"g<-1>")));
        // The option changes escapes only.
        assert_eq!(literal(b"(?+a)"), Err((ERR29, 4)));
    }

    #[test]
    fn relative_number_counts_the_capture_groups_only() {
        assert_eq!(
            parse_with(b"()(?-1)", PCRE2_NO_AUTO_CAPTURE, 0),
            Err((ERR15, 6))
        );
        // The count goes back at the start of a branch of a reset group.
        assert_eq!(parse(b"(?|(a)|(?-1))"), Err((ERR15, 11)));
        assert_eq!(
            parse(b"()(?+65534)"),
            Ok(vec![META_CAPTURE | 1, KET, META_RECURSE | 65535, 0, 10])
        );
        assert_eq!(parse(b"()(?+65535)"), Err((ERR61, 10)));
        assert_eq!(parse(b"()\\g<+65535>"), Err((ERR61, 4)));
        assert_eq!(
            parse(b"()\\g'-1'"),
            Ok(vec![META_CAPTURE | 1, KET, META_RECURSE | 1, 0, 8])
        );
        // A sign without digits is no number.
        assert_eq!(parse(b"\\g<+>"), Err((ERR62, 3)));
    }

    #[test]
    fn list_of_groups_follows_every_call_in_parentheses() {
        assert_eq!(
            parse(b"(?P>n(1))"),
            Ok(vec![BYNAME, 1, 0, 4, NUMBER | 2, 1])
        );
        assert_eq!(
            parse(b"()(?-1(1))"),
            Ok(vec![
                META_CAPTURE | 1,
                KET,
                META_RECURSE | 1,
                0,
                6,
                NUMBER | 1,
                1
            ])
        );
        assert_eq!(
            parse(b"(?&ab(<cd>,'e'))"),
            Ok(vec![
                BYNAME,
                2,
                0,
                3,
                META_CAPTURE_NAME | 4,
                2,
                META_CAPTURE_NAME | 5,
                1
            ])
        );
        assert_eq!(parse(b"(?1(1;2))"), Err((ERR24, 5)));
        assert_eq!(parse(b"(?1(a))"), Err((ERR117, 4)));
        assert_eq!(parse(b"(?R(<a"), Err((ERR42, 6)));
        assert_eq!(parse(b"(?1(1)(2))"), Err((ERR14, 6)));
    }

    #[test]
    fn call_opens_no_group() {
        assert_eq!(parse(b"(?1))"), Err((ERR22, 5)));
        assert_eq!(parse(b"((?1)"), Err((ERR14, 5)));
    }

    #[test]
    fn truncated_references_and_calls_are_errors() {
        assert_eq!(parse(b"(?P="), Err((ERR62, 4)));
        assert_eq!(parse(b"(?P>"), Err((ERR62, 4)));
        assert_eq!(parse(b"(?P>a"), Err((ERR14, 5)));
        assert_eq!(parse(b"()\\g<-1"), Err((ERR119, 7)));
    }

    #[test]
    fn extended_mode_skips_nothing_inside_references_and_calls() {
        assert_eq!(parse_with(b"(?R )", PCRE2_EXTENDED, 0), Err((ERR58, 3)));
        assert_eq!(parse_with(b"(?& n)", PCRE2_EXTENDED, 0), Err((ERR62, 3)));
        assert_eq!(parse_with(b"\\g <1>", PCRE2_EXTENDED, 0), Err((ERR57, 2)));
    }

    #[test]
    fn call_is_one_item_for_automatic_callouts() {
        assert_eq!(
            parse_with(b"(?1)", PCRE2_AUTO_CALLOUT, 0),
            Ok(vec![
                META_CALLOUT_NUMBER,
                0,
                4,
                255,
                META_RECURSE | 1,
                0,
                3,
                META_CALLOUT_NUMBER,
                4,
                0,
                255
            ])
        );
    }
}
