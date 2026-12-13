//! Substitution for a subject line with a replacement. After the part of
//! `process_data()` in pcre2test_inc.h that calls `pcre2_substitute()`, and
//! the two callout functions for it.

use std::sync::{Arc, Mutex};

use pcre2_oxide::raw::internal::valid_utf;
use pcre2_oxide::raw::{
    substitute_live, CaseText, CodeUnit, SubstituteCallout, SubstituteCalloutBlock,
    SubstituteCaseCallout, PCRE2_ERROR_NOMEMORY, PCRE2_ERROR_NULL, PCRE2_PARTIAL_HARD,
    PCRE2_PARTIAL_SOFT, PCRE2_SUBSTITUTE_CASE_LOWER, PCRE2_SUBSTITUTE_CASE_TITLE_FIRST,
    PCRE2_SUBSTITUTE_CASE_UPPER, PCRE2_SUBSTITUTE_EXTENDED, PCRE2_SUBSTITUTE_GLOBAL,
    PCRE2_SUBSTITUTE_LITERAL, PCRE2_SUBSTITUTE_MATCHED, PCRE2_SUBSTITUTE_OVERFLOW_LENGTH,
    PCRE2_SUBSTITUTE_REPLACEMENT_ONLY, PCRE2_SUBSTITUTE_UNKNOWN_UNSET,
    PCRE2_SUBSTITUTE_UNSET_EMPTY, PCRE2_UNSET,
};

use crate::callout::CalloutState;
use crate::colour::Clr;
use crate::display::{ptrunc_in, utf8_to_ord};
use crate::errors::print_error_message;
use crate::info::{pchars, pchars_in};
use crate::matching::JUNK_OFFSET;
use crate::modifiers::*;
use crate::TestCode;
use crate::{Outcome, Session};

/// The size of the buffer for the result, in code units.
const REPLACE_BUFFSIZE: usize = 256;

/// A part of a text, or nothing for offsets that do not make one.
fn part<U>(text: &[U], start: usize, end: usize) -> &[U] {
    text.get(start..end).unwrap_or_default()
}

/// The substitute callout function for the settings of a line,
/// `substitute_callout_function()`. It shows the matched text and the new
/// one, and cancels the substitution with the number to skip, or stops
/// with the number to stop at. The output goes where the match callouts
/// write, so that both come out in their order.
pub(crate) fn substitute_callout_function<U: CodeUnit>(
    state: Arc<Mutex<CalloutState>>,
    utf: bool,
    stop: u32,
    skip: u32,
) -> SubstituteCallout<U> {
    Arc::new(move |scb: &SubstituteCalloutBlock<U>| {
        let mut guard = state
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let out = &mut guard.out;
        let (old_start, old_end) = (scb.ovector[0], scb.ovector[1]);
        let [new_start, new_end] = scb.output_offsets;
        out.extend_from_slice(
            format!(
                "{:2}({}) Old {old_start} {old_end} \"",
                scb.subscount, scb.oveccount
            )
            .as_bytes(),
        );
        pchars(out, part(scb.input, old_start, old_end), utf);
        out.extend_from_slice(format!("\" New {new_start} {new_end} \"").as_bytes());
        pchars(out, part(scb.output, new_start, new_end), utf);

        let mut result = 0;
        if scb.subscount == stop {
            result = -1;
            out.extend_from_slice(b" STOPPED");
        } else if scb.subscount == skip {
            result = 1;
            out.extend_from_slice(b" SKIPPED");
        }
        out.extend_from_slice(b"\"\n");
        result
    })
}

/// The change of case of the test callout for the next one or two
/// characters, `case_transform()` of pcre2test.c. The letters stand for the
/// cases of Unicode that are of interest, such as a character that grows
/// in upper case or one whose lower case depends on what follows. Gives
/// the number of characters read, the number to write and the two
/// characters, or nothing for the character that stops a substitution.
fn case_transform(
    to_case: i32,
    num_in: usize,
    c1: u32,
    c2: u32,
) -> Option<(usize, usize, u32, u32)> {
    if c1 == u32::from(b'!') {
        return None;
    }
    // The letters of interest are ASCII. Any other character has no case.
    let (Ok(letter), next) = (u8::try_from(c1), u8::try_from(c2).unwrap_or(0)) else {
        return Some((1, 1, c1, c2));
    };
    let lower = to_case == PCRE2_SUBSTITUTE_CASE_LOWER;
    let upper = to_case == PCRE2_SUBSTITUTE_CASE_UPPER;
    let title = to_case == PCRE2_SUBSTITUTE_CASE_TITLE_FIRST;
    let pair = num_in == 2;
    // A character has no case unless it is listed here.
    let one = |c: u8| Some((1, 1, u32::from(c), c2));
    let grown = |c: u8, d: u8| Some((1, 2, u32::from(c), u32::from(d)));
    let shrunk = |c: u8| Some((2, 1, u32::from(c), c2));

    match letter {
        // A plain pair of cases, with switched letters.
        b'a' if !lower => one(b'B'),
        b'B' if lower => one(b'a'),
        // A letter with a title case of its own, like the ligature DZ.
        b'd' if !lower => one(if title { b'D' } else { b'Z' }),
        b'D' if !title => one(if lower { b'd' } else { b'Z' }),
        b'Z' if !upper => one(if lower { b'd' } else { b'D' }),
        // A letter that grows in upper case, like the German sharp s.
        b'f' if !lower => grown(b'S', b'S'),
        b's' if !lower => one(b'S'),
        b'S' if lower => one(b's'),
        // Letters that grow and shrink.
        b'O' if pair && next == b'O' && lower => shrunk(b'o'),
        b'o' if !lower => grown(b'O', b'O'),
        b'p' if pair && next == b'p' && !lower => shrunk(b'P'),
        b'P' if lower => grown(b'p', b'p'),
        // A ligature that grows, like fi.
        b'l' if !lower => grown(b'M', if title { b'n' } else { b'N' }),
        b'M' if lower => one(b'm'),
        b'm' if !lower => one(b'M'),
        b'N' if lower => one(b'n'),
        b'n' if !lower => one(b'N'),
        // A lower case that depends on what follows, like the Greek sigma.
        b'c' | b'k' if !lower => one(b'K'),
        b'K' if lower => one(if !pair || next == b' ' { b'c' } else { b'k' }),
        // Two letters with one title, like the Dutch IJ.
        b'i' | b'I' if pair && matches!(next, b'j' | b'J') && title => {
            Some((2, 2, u32::from(b'I'), u32::from(b'J')))
        }
        b'i' if !lower => one(b'I'),
        b'I' if lower => one(b'i'),
        b'j' if !lower => one(b'J'),
        b'J' if lower => one(b'j'),
        _ => one(letter),
    }
}

/// The case callout function of the driver,
/// `substitute_case_callout_function()`.
pub(crate) fn substitute_case_callout_function<U: CodeUnit>() -> SubstituteCaseCallout<U> {
    Arc::new(|text: CaseText<'_, U>, output: &mut [U], to_case: i32| {
        // The text can lie in the output, so the function reads a copy.
        let input = match text {
            CaseText::Apart(text) => text.to_vec(),
            CaseText::InPlace(range) => output[range].to_vec(),
        };
        let mut to_case = to_case;
        let mut written = 0;
        let mut i = 0;
        while i < input.len() {
            let num_in = if i + 1 < input.len() { 2 } else { 1 };
            let c1 = input[i].to_u32();
            let c2 = input.get(i + 1).map_or(0, |&c| c.to_u32());
            let Some((num_read, num_write, c1, c2)) = case_transform(to_case, num_in, c1, c2)
            else {
                written = usize::MAX;
                break;
            };
            i += num_read;
            if to_case == PCRE2_SUBSTITUTE_CASE_TITLE_FIRST {
                to_case = PCRE2_SUBSTITUTE_CASE_LOWER;
            }
            // Once a character has no room, the following ones have none
            // either, as the count is then above the room.
            if written + num_write <= output.len() {
                output[written] = U::from_u32(c1);
                if num_write > 1 {
                    output[written + 1] = U::from_u32(c2);
                }
            }
            written += num_write;
        }
        // A callout may leave anything in a buffer that is too small.
        if written > output.len() {
            output.fill(U::from_u32(0xcdcd_cdcd));
        }
        written
    })
}

/// Copies a string of the test input for a substitution into code units
/// of the width, `copy_substitute_string()`. In UTF mode valid UTF-8 gives
/// its characters. Any other string gives its bytes, so that a string that
/// is no valid UTF can be made.
fn copy_substitute_string<U: CodeUnit>(utf: bool, input: &[u8]) -> Vec<U> {
    if !utf || valid_utf(input).is_err() {
        return input.iter().map(|&c| U::from_u32(u32::from(c))).collect();
    }
    let mut output = Vec::with_capacity(input.len());
    let mut p = 0;
    while p < input.len() {
        let (length, c) = utf8_to_ord(&input[p..]);
        p += length.max(1) as usize;
        let mut units = [U::default(); 6];
        let count = U::ord2utf(c, &mut units);
        output.extend_from_slice(&units[..count]);
    }
    output
}

impl<U: CodeUnit> Session<'_, U> {
    /// Replaces the match, or every match, of the pattern in a subject by
    /// the replacement of the line and shows the result.
    pub(crate) fn substitute_subject(
        &mut self,
        code: &TestCode<U>,
        subject: &[U],
        utf: bool,
    ) -> Outcome {
        let control = self.dat_datctl.shared.control;
        let control2 = self.dat_datctl.shared.control2;
        let options = self.dat_datctl.shared.options;
        let offset = self.dat_datctl.offset;
        let replacement = self
            .dat_datctl
            .shared
            .replacement
            .clone()
            .unwrap_or_default();
        let zero_terminate = control & CTL_ZERO_TERMINATE != 0;
        let null_subject = control2 & CTL2_NULL_SUBJECT != 0;
        let null_context = control & CTL_NULLCONTEXT != 0;
        let flag = |set: bool, option: u32| if set { option } else { 0 };

        // The offsets start as junk, to show the ones that are not set.
        self.match_data.fill_ovector(JUNK_OFFSET);
        if self.timing.timeitm != 0 {
            self.cprint(
                Clr::TestError,
                "** Timing is not supported with replace: ignored\n",
            );
        }
        if control & CTL_ALTGLOBAL != 0 {
            self.cprint(
                Clr::TestError,
                "** Altglobal is not supported with replace: ignored\n",
            );
        }

        // The subject is kept in one place, as a match that is passed in
        // must be for the subject at the same address. With zero_terminate
        // the library sees it up to its first zero. A missing subject is an
        // empty one only with a length of zero, and the length of a string
        // that a zero ends does not count as zero.
        let mut buffer = subject.to_vec();
        let ulen = buffer.len();
        let seen = |buffer: &[U], length: usize| {
            if zero_terminate {
                let end = buffer.iter().position(|&c| c.to_u32() == 0);
                end.unwrap_or(buffer.len())
            } else {
                length
            }
        };
        let mut slen = seen(&buffer, ulen);
        let mut missing = null_subject && (zero_terminate || slen != 0);

        // A substitution after a match of its own passes that match in.
        let emoption = flag(
            control2 & CTL2_SUBSTITUTE_MATCHED != 0,
            PCRE2_SUBSTITUTE_MATCHED,
        );
        if emoption != 0 {
            self.callouts().reset();
            // A match of the DFA algorithm is refused by the substitution.
            if control & CTL_DFA != 0 {
                self.dfa_workspace[0] = -1;
            }
            self.match_once(code, &buffer[..slen], offset, options);
            self.flush_callouts();
        }

        let xoptions = emoption
            | flag(control & CTL_GLOBAL != 0, PCRE2_SUBSTITUTE_GLOBAL)
            | flag(
                control2 & CTL2_SUBSTITUTE_EXTENDED != 0,
                PCRE2_SUBSTITUTE_EXTENDED,
            )
            | flag(
                control2 & CTL2_SUBSTITUTE_LITERAL != 0,
                PCRE2_SUBSTITUTE_LITERAL,
            )
            | flag(
                control2 & CTL2_SUBSTITUTE_OVERFLOW_LENGTH != 0,
                PCRE2_SUBSTITUTE_OVERFLOW_LENGTH,
            )
            | flag(
                control2 & CTL2_SUBSTITUTE_REPLACEMENT_ONLY != 0,
                PCRE2_SUBSTITUTE_REPLACEMENT_ONLY,
            )
            | flag(
                control2 & CTL2_SUBSTITUTE_UNKNOWN_UNSET != 0,
                PCRE2_SUBSTITUTE_UNKNOWN_UNSET,
            )
            | flag(
                control2 & CTL2_SUBSTITUTE_UNSET_EMPTY != 0,
                PCRE2_SUBSTITUTE_UNSET_EMPTY,
            );

        // A replacement that starts with a number in brackets sets the
        // size of the buffer for the result.
        let mut text = &replacement[..];
        let mut nsize = REPLACE_BUFFSIZE;
        if text.first() == Some(&b'[') {
            let digits = text[1..].iter().take_while(|c| c.is_ascii_digit()).count();
            let n = text[1..=digits].iter().fold(0usize, |n, &c| {
                n.wrapping_mul(10).wrapping_add(usize::from(c - b'0'))
            });
            if text.get(digits + 1) != Some(&b']') {
                self.cprint(Clr::TestError, "** Bad buffer size in replacement string\n");
                return Outcome::Ok;
            }
            text = &text[digits + 2..];
            if n > nsize {
                self.cprint(
                    Clr::TestError,
                    &format!("** Replacement buffer setting ({n}) is too large (max {nsize})\n"),
                );
                return Outcome::Ok;
            }
            nsize = n;
        }
        let text: Vec<U> = copy_substitute_string(utf, text);
        let rlen = seen(&text, text.len());
        let null_replacement = control2 & CTL2_NULL_REPLACEMENT != 0;
        missing |= null_replacement && (zero_terminate || rlen != 0);
        // A missing buffer is an empty one only with a room of zero.
        missing |= control2 & CTL2_NULL_SUBSTITUTE_BUFFER != 0 && nsize != 0;

        // The substitute_subject modifier changes the subject between the
        // match and the substitution. The subject stays where it is and
        // can get shorter.
        if let Some(changed) = &self.dat_datctl.substitute_subject {
            let changed: Vec<U> = copy_substitute_string(utf, changed);
            if changed.len() > ulen {
                self.cprint(
                    Clr::TestError,
                    "** substitute_subject is longer than match subject buffer\n",
                );
                return Outcome::Ok;
            }
            if !null_subject {
                buffer[..changed.len()].copy_from_slice(&changed);
                if changed.len() < ulen {
                    buffer[changed.len()] = U::default();
                }
            }
            slen = seen(&buffer, changed.len());
            missing |= null_subject && (zero_terminate || slen != 0);
        }

        let substitute_callout = (control2 & CTL2_SUBSTITUTE_CALLOUT != 0).then(|| {
            substitute_callout_function(
                Arc::clone(&self.callout_state),
                utf,
                self.dat_datctl.shared.substitute_stop,
                self.dat_datctl.shared.substitute_skip,
            )
        });
        self.dat_context.set_substitute_callout(substitute_callout);
        let case_callout =
            (control2 & CTL2_SUBSTITUTE_CASE_CALLOUT != 0).then(substitute_case_callout_function);
        self.dat_context.set_substitute_case_callout(case_callout);

        // The library refuses a partial match before it looks at its
        // strings. After that a string that is missing is an error.
        let partial = options & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0;
        let refused = partial && xoptions & PCRE2_SUBSTITUTE_REPLACEMENT_ONLY == 0;
        let mut result = vec![U::default(); nsize];
        let mut length = PCRE2_UNSET;
        // The block of a substitution without match data comes from the
        // memory of the match context, or of the pattern without one,
        // pcre2_substitute.c.
        let memory = if null_context {
            code.memory().clone()
        } else {
            self.memory.clone()
        };
        let own_data = control2 & CTL2_NULL_SUBSTITUTE_MATCH_DATA == 0;
        let replacement = if null_replacement { &[] } else { &text[..rlen] };
        let mut substitute_once = |session: &mut Self, length: &mut usize| {
            if missing && !refused {
                *length = PCRE2_UNSET;
                return PCRE2_ERROR_NULL;
            }
            let context = &session.dat_context;
            substitute_live(
                code,
                &buffer[..slen],
                offset,
                options | xoptions,
                own_data.then_some(&mut session.match_data),
                &|| (!null_context).then_some(context),
                replacement,
                &mut result,
                length,
                &memory,
            )
        };
        if self.malloc_testing {
            self.match_data.reset_heapframes();
        }
        self.callouts().reset();
        self.memory.reset_called();
        let mut rc = substitute_once(self, &mut length);
        self.flush_callouts();
        // With -malloc the substitution is repeated with a failure of each
        // request of memory in turn.
        if self.malloc_testing && control2 & CTL2_SUBSTITUTE_CALLOUT == 0 {
            let target = self.memory.called();
            for i in 0..=target {
                self.match_data.reset_heapframes();
                self.callouts().reset();
                self.memory.reset_called();
                self.callouts().silent = true;
                self.memory.fail_after(Some(i));
                rc = substitute_once(self, &mut length);
                self.memory.fail_after(None);
                self.callouts().silent = false;
                self.flush_callouts();
                if i < target && rc != PCRE2_ERROR_NOMEMORY {
                    self.cprint(
                        Clr::TestError,
                        &format!("** malloc() Substitution test did not fail as expected ({rc})\n"),
                    );
                    return Outcome::Abend;
                }
            }
        }

        if rc < 0 {
            let in_replacement = rc != PCRE2_ERROR_NOMEMORY && length != PCRE2_UNSET;
            self.cprint(Clr::ApiError, &format!("Failed: error {rc}"));
            if in_replacement {
                self.cprint(
                    Clr::ApiError,
                    &format!(" at offset {length} in replacement"),
                );
            }
            self.cprint(Clr::ApiError, ": ");
            if !print_error_message::<U>(&mut self.out, rc, "", "", false) {
                return Outcome::Abend;
            }
            if rc == PCRE2_ERROR_NOMEMORY && xoptions & PCRE2_SUBSTITUTE_OVERFLOW_LENGTH != 0 {
                self.cprint(
                    Clr::ApiError,
                    &format!(": {} code units are needed", length as i64),
                );
            }
            // The place of the error, with the replacement around it.
            if in_replacement {
                self.cprint(Clr::ApiError, "\n        here: ");
                if length > 0 {
                    ptrunc_in(&mut self.out, Clr::Input, &text, length, true, utf);
                    self.print(" ");
                }
                self.cprint(Clr::ApiError, "|<--|");
                if length < text.len() {
                    self.print(" ");
                    ptrunc_in(&mut self.out, Clr::Input, &text, length, false, utf);
                }
            }
        } else {
            self.cprint(Clr::ApiError, &format!("{rc:2}: "));
            pchars_in(&mut self.out, Clr::ApiError, part(&result, 0, length), utf);
        }
        self.print("\n");
        self.memory.set_show(false);

        if control2 & CTL2_ALLVECTOR != 0 {
            let ovector = self.match_data.ovector().to_vec();
            self.show_ovector(&ovector);
        }
        // The match data that the substitution was given stays as its last
        // match left it, and the copy and get modifiers read it.
        if own_data {
            let rc = self.match_data.rc();
            let count = if rc == 0 {
                self.match_data.ovector().len() / 2
            } else {
                usize::try_from(rc).unwrap_or(0)
            };
            // A copy of the subject is older than a substitute_subject.
            let copied = self.match_data.copied_subject().map(<[U]>::to_vec);
            let subject = copied.as_deref().unwrap_or(&buffer);
            if !self.copy_and_get(code, subject, utf, count) {
                return Outcome::Abend;
            }
        }
        if control2 & CTL2_HEAPFRAMES_SIZE != 0 && control & CTL_DFA == 0 {
            let size = self.match_data.heapframes_size();
            self.cprint(
                Clr::Profiling,
                &format!("Heapframes size in match_data: {size}\n"),
            );
        }
        Outcome::Ok
    }
}
