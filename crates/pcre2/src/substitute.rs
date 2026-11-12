//! Substitution. A match of a pattern in a subject, or every match, is
//! replaced by a replacement string, which can refer to the captured
//! strings. After pcre2_substitute.c.
//!
//! The match data of the original points to its pattern and subject. Here
//! the match data keeps their addresses, which is enough to tell whether a
//! match that is passed in was made with the same ones.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use crate::compile::escape::{check_escape, ESC_b, ESC_g, ESC_v, ESC_E, ESC_Q};
use crate::compile::Code;
use crate::config::MAX_NAME_SIZE;
use crate::consts::*;
use crate::context::MatchContext;
use crate::internal::{CTYPES_OFFSET, CTYPE_WORD};
use crate::match_data::MatchData;
use crate::match_next::next_match;
use crate::r#match::match_pattern;
use crate::substring::{nametable_number, substring_length_bynumber, substring_nametable_scan};
use crate::ucd::{ucd_chartype, UCP_GENTYPE, UCP_L, UCP_ND};
use crate::utf::{forward_char, get_char_inc, get_char_len, ord2utf, valid_utf};

/// The most texts of `${n:+text}` and its like that can be nested, half of
/// `PTR_STACK_SIZE`, which counts two pointers for each.
const MAX_NESTED_TEXTS: usize = 10;

/// The options of a substitution. All other options go to the match.
const SUBSTITUTE_OPTIONS: u32 = PCRE2_SUBSTITUTE_EXTENDED
    | PCRE2_SUBSTITUTE_GLOBAL
    | PCRE2_SUBSTITUTE_LITERAL
    | PCRE2_SUBSTITUTE_MATCHED
    | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH
    | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY
    | PCRE2_SUBSTITUTE_UNKNOWN_UNSET
    | PCRE2_SUBSTITUTE_UNSET_EMPTY;

/// An error of a substitution. An error of the replacement string has the
/// offset in it, and a buffer that is too small can have the length that
/// is needed. Either one is passed back as the length of the result.
struct Failure {
    rc: i32,
    length: Option<usize>,
}

impl From<i32> for Failure {
    fn from(rc: i32) -> Self {
        Failure { rc, length: None }
    }
}

/// An error at an offset of the replacement, the exit by `PTREXIT`.
fn at(rc: i32, ptr: usize) -> Failure {
    Failure {
        rc,
        length: Some(ptr),
    }
}

/// A bad replacement at an offset, the exit by `BAD`.
fn bad(ptr: usize) -> Failure {
    at(PCRE2_ERROR_BADREPLACEMENT, ptr)
}

/// A part of the subject. Offsets that make no part give an empty one, so
/// that offsets of a match data that was changed after its match do no
/// harm.
fn span(subject: &[u8], start: usize, end: usize) -> &[u8] {
    subject.get(start..end).unwrap_or_default()
}

/// The group that a part of the replacement refers to.
enum Group<'a> {
    Number(u32),
    Name(&'a [u8]),
}

/// The texts of `${group:+set:unset}` and `${group:-default}`, as their
/// starts and ends in the replacement.
struct Condition {
    /// The form with a minus sign, which has one text.
    minus: bool,
    text1: (usize, usize),
    text2: Option<(usize, usize)>,
}

/// What follows the substitution of a group.
enum Next {
    /// The scan goes on after the reference.
    Continue,
    /// A text of a condition is processed first, from a start to an end.
    Nested(usize, usize),
}

/// The buffer of the result with its fill. After an overflow with
/// `PCRE2_SUBSTITUTE_OVERFLOW_LENGTH` nothing more is written and the
/// missing length is added up.
struct Output<'a> {
    buffer: &'a mut [u8],
    /// The length of the result so far, `buff_offset`.
    offset: usize,
    overflowed: bool,
    extra_needed: usize,
    /// An overflow is no error, the needed length is computed.
    compute_length: bool,
}

impl Output<'_> {
    /// The room that is left, `lengthleft`.
    fn left(&self) -> usize {
        self.buffer.len() - self.offset
    }

    /// Appends a text when there is room for it, `CHECKMEMCPY`.
    fn copy(&mut self, from: &[u8]) -> Result<(), i32> {
        let length = from.len();
        if self.overflowed {
            self.extra_needed = self
                .extra_needed
                .checked_add(length)
                .ok_or(PCRE2_ERROR_TOOLARGEREPLACE)?;
        } else if self.left() < length {
            if !self.compute_length {
                return Err(PCRE2_ERROR_NOMEMORY);
            }
            self.overflowed = true;
            self.extra_needed = length - self.left();
        } else {
            self.buffer[self.offset..self.offset + length].copy_from_slice(from);
            self.offset += length;
        }
        Ok(())
    }
}

/// Finds the end of a text of `${name:+set text:unset text}`, which is an
/// unescaped `:` or `}` outside of nested `${`, `find_text_end()`. `last`
/// is set for the last text, which only `}` ends. The position moves to
/// the end character, or to where an error was found. `text` is the
/// replacement up to its current end. Returns 0 or an error code.
fn find_text_end(code: &Code, text: &[u8], ptrptr: &mut usize, last: bool) -> i32 {
    let end = text.len();
    let mut nestlevel = 0u32;
    let mut literal = false;
    let mut ptr = *ptrptr;
    let rc = loop {
        if ptr >= end {
            break PCRE2_ERROR_REPMISSINGBRACE;
        }
        let c = text[ptr];
        if literal {
            if c == b'\\' && ptr + 1 < end && text[ptr + 1] == b'E' {
                literal = false;
                ptr += 1;
            }
        } else if c == b'}' {
            if nestlevel == 0 {
                break 0;
            }
            nestlevel -= 1;
        } else if c == b':' && !last && nestlevel == 0 {
            break 0;
        } else if c == b'$' {
            if ptr + 1 < end && text[ptr + 1] == b'{' {
                nestlevel = nestlevel.wrapping_add(1);
                ptr += 1;
            }
        } else if c == b'\\' {
            // The escapes that force a case are unknown to the compiler.
            if ptr + 1 < end && matches!(text[ptr + 1], b'L' | b'l' | b'U' | b'u') {
                ptr += 2;
                continue;
            }
            ptr += 1;
            let re = &code.re;
            let escape = check_escape(
                text,
                &mut ptr,
                re.overall_options,
                re.extra_options,
                u32::from(re.top_bracket),
                false,
                None,
            );
            match escape {
                // A data character, an isolated \E, \g<name> and a
                // reference to a group need no care here. The check of
                // `${}` is lenient, and none of them can have a `}`.
                Ok((0 | ESC_b | ESC_v | ESC_E | ESC_g, _)) => {}
                Ok((ESC_Q, _)) => literal = true,
                Ok((reference, _)) if reference < 0 => {}
                _ => break PCRE2_ERROR_BADREPESCAPE,
            }
            continue;
        }
        ptr += 1;
    };
    *ptrptr = ptr;
    rc
}

/// Reads the name of a group in a replacement, `read_name_subst()`. A name
/// is not empty and has at most `MAX_NAME_SIZE` code units. The position
/// moves after the characters that can be in a name, also for a name that
/// is refused. `text` is the replacement up to its current end.
fn read_name_subst(text: &[u8], ptrptr: &mut usize, utf: bool, ctypes: &[u8]) -> bool {
    let start = *ptrptr;
    let end = text.len();
    let mut ptr = start;
    if utf {
        while ptr < end {
            let (c, _) = get_char_len(text, ptr, true);
            let chartype = ucd_chartype(c);
            if chartype != UCP_ND
                && UCP_GENTYPE[usize::from(chartype)] != UCP_L
                && c != u32::from(b'_')
            {
                break;
            }
            ptr = forward_char(text, ptr + 1, true);
        }
    } else {
        while ptr < end && ctypes[usize::from(text[ptr])] & CTYPE_WORD != 0 {
            ptr += 1;
        }
    }
    *ptrptr = ptr;
    ptr != start && ptr - start <= MAX_NAME_SIZE
}

/// The state of one call of `substitute()`.
struct Substitution<'a> {
    code: &'a Code,
    subject: &'a [u8],
    replacement: &'a [u8],
    /// The options of the substitution without the ones of the match.
    suboptions: u32,
    partial: bool,
    utf: bool,
    out: Output<'a>,
    /// `\Q` was seen and no `\E` after it. As in the original, this stays
    /// from the replacement of one match to that of the next.
    escaped_literal: bool,
}

impl<'a> Substitution<'a> {
    fn option(&self, bit: u32) -> bool {
        self.suboptions & bit != 0
    }

    /// Appends a text of the result.
    fn put(&mut self, from: &[u8]) -> Result<(), Failure> {
        Ok(self.out.copy(from)?)
    }

    /// Appends the character of the replacement at a position as it is,
    /// `LOADLITERAL`. Gives the position after it.
    fn load_literal(&mut self, ptr: usize, repend: usize) -> Result<usize, Failure> {
        let replacement = self.replacement;
        let text = &replacement[..repend];
        let mut end = ptr;
        get_char_inc(text, &mut end, self.utf);
        self.put(&text[ptr..end])?;
        Ok(end)
    }

    /// Appends the string of a group, or selects the text of a condition
    /// on the group, `GROUP_SUBSTITUTE`. `ptr` is the position after the
    /// reference, which an error passes back.
    fn group_substitute(
        &mut self,
        match_data: &MatchData,
        group: &Group,
        condition: Option<&Condition>,
        ptr: usize,
    ) -> Result<Next, Failure> {
        let code = self.code;
        let ovector = &match_data.ovector;
        let unknown_unset = self.option(PCRE2_SUBSTITUTE_UNKNOWN_UNSET);

        // Of the groups with one name the first one that is set is taken.
        // An unknown name can stand for a group that does not exist.
        let number = match *group {
            Group::Number(number) => number,
            Group::Name(name) => match substring_nametable_scan(code, name) {
                Err(PCRE2_ERROR_NOSUBSTRING) if unknown_unset => u32::from(code.re.top_bracket) + 1,
                Err(rc) => return Err(at(rc, ptr)),
                Ok((first, last)) => {
                    let mut found = None;
                    for index in first..=last {
                        let number = nametable_number(code, index);
                        if number < u32::from(match_data.oveccount) {
                            if found.is_none() {
                                found = Some(number);
                            }
                            if ovector[2 * number as usize] != PCRE2_UNSET {
                                found = Some(number);
                                break;
                            }
                        }
                    }
                    found.unwrap_or_else(|| nametable_number(code, first))
                }
            },
        };

        // A group that is unset is an error, or nothing with
        // PCRE2_SUBSTITUTE_UNSET_EMPTY, unless a condition asks about it.
        let mut rc =
            substring_length_bynumber(match_data, code, number).map_or_else(|rc| rc, |_| 0);
        if rc < 0 {
            if rc == PCRE2_ERROR_NOSUBSTRING && unknown_unset {
                rc = PCRE2_ERROR_UNSET;
            }
            if rc != PCRE2_ERROR_UNSET {
                return Err(at(rc, ptr));
            }
            if condition.is_none() {
                if self.option(PCRE2_SUBSTITUTE_UNSET_EMPTY) {
                    return Ok(Next::Continue);
                }
                return Err(at(rc, ptr));
            }
        }

        // The text of a condition is processed like the replacement. The
        // form with a minus sign takes the group itself when it is set.
        if let Some(condition) = condition {
            if !(condition.minus && rc == 0) {
                let text = if rc == 0 || condition.minus {
                    Some(condition.text1)
                } else {
                    condition.text2
                };
                let (start, end) = text.unwrap_or_default();
                return Ok(Next::Nested(start, end));
            }
        }

        let (start, end) = (
            ovector[2 * number as usize],
            ovector[2 * number as usize + 1],
        );
        self.put(span(self.subject, start, end))?;
        Ok(Next::Continue)
    }

    /// Handles a dollar sign in the replacement. The position is at the
    /// sign and moves after the item. Gives the group that the item refers
    /// to, or nothing when the item is done.
    fn dollar(
        &mut self,
        match_data: &MatchData,
        ptr: &mut usize,
        repend: usize,
    ) -> Result<Option<(Group<'a>, Option<Condition>)>, Failure> {
        let code = self.code;
        let replacement = self.replacement;
        let subject = self.subject;
        let top_bracket = u32::from(code.re.top_bracket);
        let digit = |at: usize| at < repend && replacement[at].is_ascii_digit();

        *ptr += 1;
        if *ptr >= repend {
            return Err(bad(*ptr));
        }
        let mut next = replacement[*ptr];
        if next == b'$' {
            *ptr = self.load_literal(*ptr, repend)?;
            return Ok(None);
        }

        // The special sequences of Perl, JavaScript, .NET and others.
        if next == b'&' {
            *ptr += 1;
            return Ok(Some((Group::Number(0), None)));
        }
        if next == b'`' || next == b'\'' {
            *ptr += 1;
            substring_length_bynumber(match_data, code, 0).map_err(|rc| at(rc, *ptr))?;
            let text = if next == b'`' {
                span(subject, 0, match_data.ovector[0])
            } else {
                if self.partial {
                    return Err(at(PCRE2_ERROR_PARTIALSUBS, *ptr));
                }
                span(subject, match_data.ovector[1], subject.len())
            };
            self.put(text)?;
            return Ok(None);
        }
        if next == b'_' {
            // The whole subject, as in Java and .NET.
            *ptr += 1;
            if self.partial {
                return Err(at(PCRE2_ERROR_PARTIALSUBS, *ptr));
            }
            self.put(subject)?;
            return Ok(None);
        }
        if next == b'+' && !(*ptr + 1 < repend && replacement[*ptr + 1] == b'{') {
            // The highest group that is set, as in Perl. `$+{` is left
            // alone, as it is the syntax of Perl for `${name}`.
            *ptr += 1;
            let mut group = 0;
            if top_bracket == 0 {
                if !self.option(PCRE2_SUBSTITUTE_UNKNOWN_UNSET) {
                    return Err(at(PCRE2_ERROR_NOSUBSTRING, *ptr));
                }
            } else {
                // The answer needs the offsets of all groups.
                if u32::from(match_data.oveccount) < top_bracket + 1 {
                    return Err(at(PCRE2_ERROR_UNAVAILABLE, *ptr));
                }
                group = top_bracket;
                while group > 0 && match_data.ovector[2 * group as usize] == PCRE2_UNSET {
                    group -= 1;
                }
            }
            if group == 0 {
                if self.option(PCRE2_SUBSTITUTE_UNSET_EMPTY) {
                    return Ok(None);
                }
                return Err(at(PCRE2_ERROR_UNSET, *ptr));
            }
            return Ok(Some((Group::Number(group), None)));
        }

        let (mut inparens, mut inangle, mut star) = (false, false, false);
        if next == b'{' || next == b'<' {
            // `$<name>` is the syntax of JavaScript. It takes a name alone.
            inparens = next == b'{';
            inangle = !inparens;
            *ptr += 1;
            if *ptr >= repend {
                return Err(bad(*ptr));
            }
            next = replacement[*ptr];
        }
        if !inangle && next == b'*' {
            *ptr += 1;
            if *ptr >= repend {
                return Err(bad(*ptr));
            }
            next = replacement[*ptr];
            star = true;
        }

        let group = if !star && !inangle && next.is_ascii_digit() {
            let mut number = u32::from(next - b'0');
            *ptr += 1;
            while digit(*ptr) {
                number = number * 10 + u32::from(replacement[*ptr] - b'0');
                // A number above the highest group ends the scan, so the
                // number cannot overflow.
                if number > top_bracket {
                    if !self.option(PCRE2_SUBSTITUTE_UNKNOWN_UNSET) {
                        return Err(at(PCRE2_ERROR_NOSUBSTRING, *ptr));
                    }
                    *ptr += 1;
                    while digit(*ptr) {
                        *ptr += 1;
                    }
                    break;
                }
                *ptr += 1;
            }
            Group::Number(number)
        } else {
            let start = *ptr;
            let ctypes = &code.re.tables[CTYPES_OFFSET..];
            if !read_name_subst(&replacement[..repend], ptr, self.utf, ctypes) {
                return Err(bad(*ptr));
            }
            Group::Name(&replacement[start..*ptr])
        };

        // The extended syntax has `${name:+set text:unset text}` and
        // `${name:-default text}`.
        let mut condition = None;
        if inparens {
            if self.option(PCRE2_SUBSTITUTE_EXTENDED)
                && !star
                && *ptr + 2 < repend
                && replacement[*ptr] == b':'
            {
                *ptr += 1;
                let special = replacement[*ptr];
                if special != b'+' && special != b'-' {
                    return Err(at(PCRE2_ERROR_BADSUBSTITUTION, *ptr));
                }
                let text = &replacement[..repend];
                *ptr += 1;
                let start = *ptr;
                let rc = find_text_end(code, text, ptr, special == b'-');
                if rc != 0 {
                    return Err(at(rc, *ptr));
                }
                let text1 = (start, *ptr);
                let mut text2 = None;
                if special == b'+' && replacement[*ptr] == b':' {
                    *ptr += 1;
                    let start = *ptr;
                    let rc = find_text_end(code, text, ptr, true);
                    if rc != 0 {
                        return Err(at(rc, *ptr));
                    }
                    text2 = Some((start, *ptr));
                }
                condition = Some(Condition {
                    minus: special == b'-',
                    text1,
                    text2,
                });
            } else if *ptr >= repend || replacement[*ptr] != b'}' {
                return Err(at(PCRE2_ERROR_REPMISSINGBRACE, *ptr));
            }
            *ptr += 1;
        }
        if inangle {
            if *ptr >= repend || replacement[*ptr] != b'>' {
                return Err(bad(*ptr));
            }
            *ptr += 1;
        }

        // Of the names with a star only `*MARK` is known.
        if star {
            if !matches!(group, Group::Name(b"MARK")) {
                return Err(bad(*ptr));
            }
            if let Some(mark) = match_data.mark() {
                self.put(mark)?;
            }
            return Ok(None);
        }
        Ok(Some((group, condition)))
    }

    /// Handles a backslash in an extended replacement. The position is at
    /// the backslash and moves after the escape. Gives the group that the
    /// escape refers to, or nothing when the escape is done. The escapes
    /// of the compiler give `\Q`, `\E`, `\c`, `\o`, `\x`, `\g` and a
    /// backslash before a character that is no letter or digit.
    fn backslash(
        &mut self,
        ptr: &mut usize,
        repend: usize,
    ) -> Result<Option<(Group<'a>, Option<Condition>)>, Failure> {
        let code = self.code;
        let replacement = self.replacement;
        let text = &replacement[..repend];
        let bad_escape = |ptr: usize| at(PCRE2_ERROR_BADREPESCAPE, ptr);

        *ptr += 1;
        let re = &code.re;
        let escape = check_escape(
            text,
            ptr,
            re.overall_options,
            re.extra_options,
            u32::from(re.top_bracket),
            false,
            None,
        );
        let Ok((escape, ch)) = escape else {
            return Err(bad_escape(*ptr));
        };
        match escape {
            // An isolated \E is ignored.
            ESC_E => Ok(None),
            ESC_Q => {
                self.escaped_literal = true;
                Ok(None)
            }
            // In a substitution \b is a backspace and \v a vertical tab.
            0 | ESC_b | ESC_v => {
                let ch = match escape {
                    ESC_b => 0x08,
                    ESC_v => 0x0b,
                    _ => ch,
                };
                let mut temp = [0u8; 6];
                let length = if self.utf {
                    ord2utf(ch, &mut temp)
                } else {
                    temp[0] = ch as u8;
                    1
                };
                self.put(&temp[..length])?;
                Ok(None)
            }
            // \g<name>. The form with a number comes as a reference.
            ESC_g => {
                if *ptr >= repend || replacement[*ptr] != b'<' {
                    return Err(bad_escape(*ptr));
                }
                *ptr += 1;
                let start = *ptr;
                let ctypes = &code.re.tables[CTYPES_OFFSET..];
                if !read_name_subst(text, ptr, self.utf, ctypes) {
                    return Err(bad_escape(*ptr));
                }
                let name = &replacement[start..*ptr];
                if *ptr >= repend || replacement[*ptr] != b'>' {
                    return Err(bad_escape(*ptr));
                }
                *ptr += 1;
                Ok(Some((Group::Name(name), None)))
            }
            reference if reference < 0 => Ok(Some((Group::Number((-reference - 1) as u32), None))),
            _ => Err(bad_escape(*ptr)),
        }
    }

    /// Appends the replacement for the match in the match data. An
    /// extended replacement can have nested texts, which are processed
    /// like the replacement itself.
    fn expand(&mut self, match_data: &MatchData) -> Result<(), Failure> {
        let replacement = self.replacement;
        if self.option(PCRE2_SUBSTITUTE_LITERAL) {
            return self.put(replacement);
        }

        let mut ptr = 0;
        let mut repend = replacement.len();
        let mut stack: Vec<(usize, usize)> = Vec::new();
        loop {
            // At the end of a nested text the scan goes back to where the
            // text was asked for.
            if ptr >= repend {
                match stack.pop() {
                    Some(outer) => (ptr, repend) = outer,
                    None => break,
                }
                continue;
            }

            // After \Q everything up to \E is literal.
            if self.escaped_literal {
                if replacement[ptr] == b'\\' && ptr + 1 < repend && replacement[ptr + 1] == b'E' {
                    self.escaped_literal = false;
                    ptr += 2;
                } else {
                    ptr = self.load_literal(ptr, repend)?;
                }
                continue;
            }

            let reference = if replacement[ptr] == b'$' {
                self.dollar(match_data, &mut ptr, repend)?
            } else if self.option(PCRE2_SUBSTITUTE_EXTENDED) && replacement[ptr] == b'\\' {
                self.backslash(&mut ptr, repend)?
            } else {
                ptr = self.load_literal(ptr, repend)?;
                None
            };
            let Some((group, condition)) = reference else {
                continue;
            };
            match self.group_substitute(match_data, &group, condition.as_ref(), ptr)? {
                Next::Continue => {}
                Next::Nested(start, end) => {
                    if stack.len() >= MAX_NESTED_TEXTS {
                        return Err(bad(ptr));
                    }
                    stack.push((ptr, repend));
                    (ptr, repend) = (start, end);
                }
            }
        }
        Ok(())
    }

    /// Matches and replaces, once or for every match. Gives the number of
    /// substitutions and the length of the result.
    fn run(
        &mut self,
        mut start_offset: usize,
        mut options: u32,
        mut use_existing_match: bool,
        match_data: &mut MatchData,
        mcontext: Option<&MatchContext>,
    ) -> Result<(i32, usize), Failure> {
        let code = self.code;
        let subject = self.subject;
        let replacement_only = self.option(PCRE2_SUBSTITUTE_REPLACEMENT_ONLY);

        if self.utf && options & PCRE2_NO_UTF_CHECK == 0 {
            if let Err(error) = valid_utf(self.replacement) {
                match_data.startchar = error.offset;
                match_data.leftchar = 0;
                return Err(error.code.into());
            }
        }
        if start_offset > subject.len() {
            match_data.leftchar = 0;
            return Err(PCRE2_ERROR_BADOFFSET.into());
        }
        if !replacement_only {
            self.out.copy(&subject[..start_offset])?;
        }

        // With PCRE2_SUBSTITUTE_MATCHED the first match is the one of the
        // match data.
        let mut subs = 0;
        let mut goptions = 0;
        let mut ovecsave = (0, 0);
        loop {
            let rc = if use_existing_match {
                use_existing_match = false;
                match_data.rc
            } else {
                match_pattern(
                    code,
                    subject,
                    start_offset,
                    options | goptions,
                    match_data,
                    mcontext,
                )
            };
            // The subject needs one check only.
            if self.utf {
                options |= PCRE2_NO_UTF_CHECK;
            }
            if rc == PCRE2_ERROR_NOMATCH {
                break;
            }
            if rc < 0 {
                return Err(rc.into());
            }

            // A match that `\K` makes end before its start, or start
            // before the start offset, is not supported.
            let (start, end) = (match_data.ovector[0], match_data.ovector[1]);
            if end < start || start < start_offset {
                return Err(PCRE2_ERROR_BADSUBSPATTERN.into());
            }
            // Each match must end after the one before, or be an empty
            // one at the end of a match that was not empty. Otherwise the
            // loop would not end.
            let progress =
                end > ovecsave.1 || (end == start && ovecsave.1 > ovecsave.0 && end == ovecsave.1);
            if subs > 0 && !progress {
                return Err(PCRE2_ERROR_INTERNAL_DUPMATCH.into());
            }
            ovecsave = (start, end);
            if subs == i32::MAX {
                return Err(PCRE2_ERROR_TOOMANYREPLACE.into());
            }
            subs += 1;

            if !replacement_only {
                self.out.copy(span(subject, start_offset, start))?;
            }
            self.expand(match_data)?;

            if !self.option(PCRE2_SUBSTITUTE_GLOBAL) {
                start_offset = end;
                break;
            }
            match next_match(match_data, code, subject) {
                Some((next_offset, next_options)) => {
                    start_offset = next_offset;
                    goptions = next_options;
                }
                None => {
                    start_offset = end;
                    break;
                }
            }
        }

        // The rest of the subject and a zero end the result.
        if !replacement_only {
            self.out.copy(span(subject, start_offset, subject.len()))?;
        }
        self.out.copy(&[0])?;
        if self.out.overflowed {
            let needed = self
                .out
                .buffer
                .len()
                .checked_add(self.out.extra_needed)
                .ok_or(PCRE2_ERROR_TOOLARGEREPLACE)?;
            return Err(Failure {
                rc: PCRE2_ERROR_NOMEMORY,
                length: Some(needed),
            });
        }
        Ok((subs, self.out.offset - 1))
    }
}

/// Checks that a match that is passed in was made with the same pattern,
/// subject, start offset and options as the substitution has. The subject
/// can be compared by its text only when the match kept a copy of it.
/// Otherwise the address and the length must be the same.
fn check_existing_match(
    code: &Code,
    subject: &[u8],
    start_offset: usize,
    options: u32,
    match_data: &MatchData,
) -> Result<(), i32> {
    // A failed match may have left the rest of the match data unset.
    if match_data.rc < 0 && match_data.rc != PCRE2_ERROR_NOMATCH {
        return Err(match_data.rc);
    }
    if match_data.matched_by_dfa {
        return Err(PCRE2_ERROR_DFA_UFUNC);
    }
    if code.id() != match_data.code_id {
        return Err(PCRE2_ERROR_DIFFSUBSPATTERN);
    }
    let same_subject = match_data.subject_id == Some(subject.as_ptr().addr())
        || match_data.copied_subject.as_deref() == Some(subject);
    if subject.len() != match_data.subject_length || !same_subject {
        return Err(PCRE2_ERROR_DIFFSUBSSUBJECT);
    }
    if start_offset != match_data.start_offset {
        return Err(PCRE2_ERROR_DIFFSUBSOFFSET);
    }
    if options & !(SUBSTITUTE_OPTIONS | PCRE2_NO_UTF_CHECK)
        != match_data.options & !PCRE2_NO_UTF_CHECK
    {
        return Err(PCRE2_ERROR_DIFFSUBSOPTIONS);
    }
    Ok(())
}

/// Matches a compiled pattern against a subject and writes the subject
/// with the match replaced into a buffer, with a zero after it,
/// `pcre2_substitute()`. Returns the number of substitutions, or a
/// negative error code.
///
/// The length of the buffer is its room. `blength` gets the length of the
/// result without the zero. For an error of the replacement it gets the
/// offset of the error in the replacement, for a buffer that is too small
/// with `PCRE2_SUBSTITUTE_OVERFLOW_LENGTH` the length that is needed, and
/// `PCRE2_UNSET` for every other error.
///
/// The options are those of a match and the `PCRE2_SUBSTITUTE_` ones.
/// With `PCRE2_SUBSTITUTE_MATCHED` the match data has a match of the same
/// pattern and subject, which is the first one to be replaced. That match
/// data is left as it is. Any other match data gets the result of the
/// last match, and the return code of the substitution.
#[allow(clippy::too_many_arguments)]
pub fn substitute(
    code: &Code,
    subject: &[u8],
    start_offset: usize,
    options: u32,
    match_data: Option<&mut MatchData>,
    mcontext: Option<&MatchContext>,
    replacement: &[u8],
    buffer: &mut [u8],
    blength: &mut usize,
) -> i32 {
    *blength = PCRE2_UNSET;

    // A partial match cannot be replaced, and the text after one is not
    // known, so a partial match is allowed for the replacement alone.
    let partial = options & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0;
    if partial && options & PCRE2_SUBSTITUTE_REPLACEMENT_ONLY == 0 {
        return PCRE2_ERROR_BADOPTION;
    }

    // Without a match data, and for a match that is passed in, the work is
    // done in a block of its own. The block of the caller with a match
    // stays as it is.
    let use_existing_match = options & PCRE2_SUBSTITUTE_MATCHED != 0;
    let mut internal;
    let mut options = options;
    let (match_data, external) = match match_data {
        Some(external) if !use_existing_match => (external, true),
        Some(external) => {
            if let Err(rc) = check_existing_match(code, subject, start_offset, options, external) {
                return rc;
            }
            internal = external.clone();
            internal.copied_subject = None;
            (&mut internal, false)
        }
        None if use_existing_match => return PCRE2_ERROR_NULL,
        None => {
            internal = MatchData::from_pattern(code);
            (&mut internal, false)
        }
    };
    // An internal block needs no copy of the subject.
    if !external {
        options &= !PCRE2_COPY_MATCHED_SUBJECT;
    }

    let suboptions = options & SUBSTITUTE_OPTIONS;
    let mut substitution = Substitution {
        code,
        subject,
        replacement,
        suboptions,
        partial,
        utf: code.re.overall_options & PCRE2_UTF != 0,
        out: Output {
            buffer,
            offset: 0,
            overflowed: false,
            extra_needed: 0,
            compute_length: suboptions & PCRE2_SUBSTITUTE_OVERFLOW_LENGTH != 0,
        },
        escaped_literal: false,
    };
    let result = substitution.run(
        start_offset,
        options & !SUBSTITUTE_OPTIONS,
        use_existing_match,
        match_data,
        mcontext,
    );
    let rc = match result {
        Ok((subs, length)) => {
            *blength = length;
            subs
        }
        Err(failure) => {
            if let Some(length) = failure.length {
                *blength = length;
            }
            failure.rc
        }
    };
    if external {
        match_data.rc = rc;
    }
    rc
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;

    /// The result of a substitution in a buffer of a size, or the error
    /// code with the length that is passed back.
    fn sized(
        pattern: &[u8],
        subject: &[u8],
        options: u32,
        replacement: &[u8],
        size: usize,
    ) -> Result<(i32, Vec<u8>), (i32, usize)> {
        let code = compile(pattern, 0, None).unwrap();
        let mut buffer = vec![0xcd; size];
        let mut length = 0;
        let rc = substitute(
            &code,
            subject,
            0,
            options,
            None,
            None,
            replacement,
            &mut buffer,
            &mut length,
        );
        if rc < 0 {
            return Err((rc, length));
        }
        assert_eq!(buffer[length], 0);
        Ok((rc, buffer[..length].to_vec()))
    }

    fn sub(
        pattern: &[u8],
        subject: &[u8],
        options: u32,
        replacement: &[u8],
    ) -> Result<(i32, Vec<u8>), (i32, usize)> {
        sized(pattern, subject, options, replacement, 64)
    }

    fn done(count: i32, text: &[u8]) -> Result<(i32, Vec<u8>), (i32, usize)> {
        Ok((count, text.to_vec()))
    }

    const EXTENDED: u32 = PCRE2_SUBSTITUTE_EXTENDED;
    const GLOBAL: u32 = PCRE2_SUBSTITUTE_GLOBAL;

    #[test]
    fn one_match_or_every_match_is_replaced() {
        assert_eq!(sub(b"a(.)", b"abacad", 0, b"<$1>"), done(1, b"<b>acad"));
        assert_eq!(
            sub(b"a(.)", b"abacad", GLOBAL, b"<$1>"),
            done(3, b"<b><c><d>")
        );
        assert_eq!(sub(b"x", b"abc", GLOBAL, b"y"), done(0, b"abc"));
        assert_eq!(
            sub(b"a", b"banana", GLOBAL | PCRE2_SUBSTITUTE_LITERAL, b"$1"),
            done(3, b"b$1n$1n$1")
        );
        assert_eq!(
            sub(
                b"a(.)",
                b"abacad",
                GLOBAL | PCRE2_SUBSTITUTE_REPLACEMENT_ONLY,
                b"<$1>"
            ),
            done(3, b"<b><c><d>")
        );
    }

    #[test]
    fn the_subject_before_the_start_offset_is_kept() {
        let code = compile(b"a", 0, None).unwrap();
        let mut buffer = [0; 8];
        let mut length = 0;
        let mut run = |offset| {
            let rc = substitute(
                &code,
                b"aaa",
                offset,
                0,
                None,
                None,
                b"b",
                &mut buffer,
                &mut length,
            );
            (rc, length, buffer)
        };
        let (rc, length, buffer) = run(1);
        assert_eq!((rc, &buffer[..length]), (1, &b"aba"[..]));
        let (rc, length, _) = run(4);
        assert_eq!((rc, length), (PCRE2_ERROR_BADOFFSET, PCRE2_UNSET));
    }

    #[test]
    fn conditions_select_a_text_by_a_group() {
        assert_eq!(
            sub(
                b"(a)(b)?",
                b"a ab",
                GLOBAL | EXTENDED,
                b"${2:+yes:no}|${2:-def}"
            ),
            done(2, b"no|def yes|b")
        );
        // Ten texts can be nested, an eleventh is refused.
        let nested = |depth: usize| {
            let mut text = b"${1:+".repeat(depth);
            text.push(b'y');
            text.extend(b"}".repeat(depth));
            sub(b"(a)|(b)", b"a", EXTENDED, &text)
        };
        assert_eq!(nested(10), done(1, b"y"));
        assert_eq!(nested(11), Err((PCRE2_ERROR_BADREPLACEMENT, 57)));
    }

    #[test]
    fn errors_of_the_replacement_have_their_offsets() {
        let failed = |pattern: &[u8], options, replacement: &[u8]| {
            sub(pattern, b"ab", options, replacement).unwrap_err()
        };
        assert_eq!(failed(b"a", 0, b"x$"), (PCRE2_ERROR_BADREPLACEMENT, 2));
        assert_eq!(failed(b"a", 0, b"$<n"), (PCRE2_ERROR_BADREPLACEMENT, 3));
        assert_eq!(
            failed(b"a", 0, b"${*MARKER}"),
            (PCRE2_ERROR_BADREPLACEMENT, 10)
        );
        assert_eq!(failed(b"(a)", 0, b"${1"), (PCRE2_ERROR_REPMISSINGBRACE, 3));
        assert_eq!(failed(b"(a)(b)", 0, b"$3"), (PCRE2_ERROR_NOSUBSTRING, 2));
        assert_eq!(failed(b"(a)(b)", 0, b"$30"), (PCRE2_ERROR_NOSUBSTRING, 2));
        assert_eq!(
            failed(b"a", EXTENDED, b"\\j"),
            (PCRE2_ERROR_BADREPESCAPE, 2)
        );
        assert_eq!(
            failed(b"a", EXTENDED, b"ab\\"),
            (PCRE2_ERROR_BADREPESCAPE, 3)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"${1:x}"),
            (PCRE2_ERROR_BADSUBSTITUTION, 4)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"${1:+a\\}"),
            (PCRE2_ERROR_REPMISSINGBRACE, 8)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"\\g<x"),
            (PCRE2_ERROR_BADREPESCAPE, 4)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"\\g<1"),
            (PCRE2_ERROR_BADREPESCAPE, 4)
        );
        assert_eq!(
            failed(b"(a)", EXTENDED, b"\\g<2>"),
            (PCRE2_ERROR_NOSUBSTRING, 5)
        );
    }

    #[test]
    fn a_buffer_that_is_too_small_can_give_the_needed_length() {
        let small = |options| sized(b"a", b"banana", options, b"long", 4).unwrap_err();
        assert_eq!(small(0), (PCRE2_ERROR_NOMEMORY, PCRE2_UNSET));
        assert_eq!(
            small(PCRE2_SUBSTITUTE_OVERFLOW_LENGTH),
            (PCRE2_ERROR_NOMEMORY, 10)
        );
        assert_eq!(
            small(GLOBAL | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH),
            (PCRE2_ERROR_NOMEMORY, 16)
        );
        // The zero at the end needs room too.
        assert_eq!(sized(b"a", b"a", 0, b"bcd", 4), done(1, b"bcd"));
        assert!(sized(b"a", b"a", 0, b"bcd", 3).is_err());
        assert!(sized(b"a", b"a", 0, b"bcd", 0).is_err());
    }

    #[test]
    fn a_quote_without_an_end_stays_for_the_next_match() {
        assert_eq!(
            sub(b"a", b"aa", GLOBAL | EXTENDED, b"x\\Q$1"),
            done(2, b"x$1x\\Q$1")
        );
    }

    #[test]
    fn a_partial_match_is_for_the_replacement_alone() {
        let only = PCRE2_SUBSTITUTE_REPLACEMENT_ONLY | PCRE2_PARTIAL_SOFT;
        assert_eq!(
            sub(b"a", b"a", PCRE2_PARTIAL_SOFT, b"x"),
            Err((PCRE2_ERROR_BADOPTION, PCRE2_UNSET))
        );
        assert_eq!(
            sub(b"ab", b"a", only, b"x$'"),
            Err((PCRE2_ERROR_PARTIAL, PCRE2_UNSET))
        );
        assert_eq!(sub(b"a(?=b)", b"ab", only, b"[$&]"), done(1, b"[a]"));
        assert_eq!(
            sub(b"a(?=b)", b"ab", only, b"[$']"),
            Err((PCRE2_ERROR_PARTIALSUBS, 3))
        );
        assert_eq!(
            sub(b"a(?=b)", b"ab", only, b"[$_]"),
            Err((PCRE2_ERROR_PARTIALSUBS, 3))
        );
    }

    /// A substitution that starts from a match in a match data.
    fn matched(
        code: &Code,
        subject: &[u8],
        offset: usize,
        options: u32,
        match_data: Option<&mut MatchData>,
    ) -> (i32, Vec<u8>) {
        let mut buffer = [0; 32];
        let mut length = 0;
        let rc = substitute(
            code,
            subject,
            offset,
            options | PCRE2_SUBSTITUTE_MATCHED,
            match_data,
            None,
            b"<$1>",
            &mut buffer,
            &mut length,
        );
        let text = if rc < 0 { &[][..] } else { &buffer[..length] };
        (rc, text.to_vec())
    }

    #[test]
    fn a_match_that_is_passed_in_is_the_first_to_be_replaced() {
        let code = compile(b"a(.)", 0, None).unwrap();
        let subject = b"abac".to_vec();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(match_pattern(&code, &subject, 0, 0, &mut data, None), 2);

        assert_eq!(
            matched(&code, &subject, 0, GLOBAL, Some(&mut data)),
            (2, b"<b><c>".to_vec())
        );
        // The match data of the caller is left alone.
        assert_eq!((data.rc(), data.ovector()), (2, &[0, 2, 1, 2][..]));

        let failed = |code: &Code, subject: &[u8], offset, options, data: &mut MatchData| {
            matched(code, subject, offset, options, Some(data)).0
        };
        let other = code.clone();
        assert_eq!(
            failed(&other, &subject, 0, 0, &mut data),
            PCRE2_ERROR_DIFFSUBSPATTERN
        );
        let copy = subject.clone();
        assert_eq!(
            failed(&code, &copy, 0, 0, &mut data),
            PCRE2_ERROR_DIFFSUBSSUBJECT
        );
        assert_eq!(
            failed(&code, &subject[..3], 0, 0, &mut data),
            PCRE2_ERROR_DIFFSUBSSUBJECT
        );
        assert_eq!(
            failed(&code, &subject, 1, 0, &mut data),
            PCRE2_ERROR_DIFFSUBSOFFSET
        );
        assert_eq!(
            failed(&code, &subject, 0, PCRE2_NOTEMPTY, &mut data),
            PCRE2_ERROR_DIFFSUBSOPTIONS
        );
        assert_eq!(matched(&code, &subject, 0, 0, None).0, PCRE2_ERROR_NULL);

        // A match that kept a copy of the subject is good for a subject
        // with the same text.
        let options = PCRE2_COPY_MATCHED_SUBJECT;
        assert_eq!(
            match_pattern(&code, &subject, 0, options, &mut data, None),
            2
        );
        assert_eq!(
            matched(&code, &copy, 0, options, Some(&mut data)),
            (1, b"<b>ac".to_vec())
        );
        assert_eq!(
            failed(&code, b"abab", 0, options, &mut data),
            PCRE2_ERROR_DIFFSUBSSUBJECT
        );

        // A failure to match replaces nothing, another error is passed on.
        let unmatched = b"xyz".to_vec();
        assert_eq!(match_pattern(&code, &unmatched, 0, 0, &mut data, None), -1);
        assert_eq!(
            matched(&code, &unmatched, 0, 0, Some(&mut data)),
            (0, b"xyz".to_vec())
        );
        assert_eq!(
            match_pattern(&code, &subject, 9, 0, &mut data, None),
            PCRE2_ERROR_BADOFFSET
        );
        assert_eq!(
            failed(&code, &subject, 9, 0, &mut data),
            PCRE2_ERROR_BADOFFSET
        );
    }

    #[test]
    fn a_match_data_of_the_caller_gets_the_last_match_and_the_count() {
        let code = compile(b"a(.)", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut buffer = [0; 32];
        let mut length = 0;
        let mut run = |replacement: &[u8], data: &mut MatchData| {
            let rc = substitute(
                &code,
                b"abac",
                0,
                0,
                Some(data),
                None,
                replacement,
                &mut buffer,
                &mut length,
            );
            (rc, length, buffer)
        };
        let (rc, length, buffer) = run(b"$1", &mut data);
        assert_eq!((rc, &buffer[..length]), (1, &b"bac"[..]));
        assert_eq!((data.rc(), data.ovector()), (1, &[0, 2, 1, 2][..]));
        let (rc, length, _) = run(b"$", &mut data);
        assert_eq!((rc, length), (PCRE2_ERROR_BADREPLACEMENT, 1));
        assert_eq!(data.rc(), PCRE2_ERROR_BADREPLACEMENT);
    }

    #[test]
    fn a_replacement_in_utf_mode_must_be_valid() {
        let code = compile(b"a", PCRE2_UTF, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        let mut buffer = [0; 32];
        let mut length = 0;
        let mut run = |options, data: &mut MatchData| {
            let rc = substitute(
                &code,
                b"a",
                0,
                options,
                Some(data),
                None,
                b"x\xff",
                &mut buffer,
                &mut length,
            );
            (rc, length)
        };
        assert_eq!(run(0, &mut data), (PCRE2_ERROR_UTF8_ERR21, PCRE2_UNSET));
        assert_eq!(data.startchar(), 1);
        assert_eq!(run(PCRE2_NO_UTF_CHECK, &mut data), (1, 2));
    }

    #[test]
    fn no_replacement_makes_a_panic() {
        let code = compile(b"(?<n>a)|(b)", 0, None).unwrap();
        let utf = compile(b"(?<n>a)|(b)", PCRE2_UTF, None).unwrap();
        let alphabet = b"${}:+-\\QEg<>*1n\xc3\xa9";
        let mut buffer = [0; 12];
        let mut length = 0;
        let mut text = Vec::new();
        // Every string of up to four of the characters.
        for number in 0..alphabet.len().pow(4) {
            text.clear();
            let mut rest = number;
            while rest > 0 {
                text.push(alphabet[rest % alphabet.len()]);
                rest /= alphabet.len();
            }
            for (code, options) in [
                (&code, GLOBAL | EXTENDED | PCRE2_SUBSTITUTE_OVERFLOW_LENGTH),
                (
                    &utf,
                    EXTENDED | PCRE2_SUBSTITUTE_UNKNOWN_UNSET | PCRE2_NO_UTF_CHECK,
                ),
            ] {
                let rc = substitute(
                    code,
                    b"ab\xc3",
                    0,
                    options,
                    None,
                    None,
                    &text,
                    &mut buffer,
                    &mut length,
                );
                assert!(rc <= 2, "{text:?} gives {rc}");
            }
        }
    }
}
