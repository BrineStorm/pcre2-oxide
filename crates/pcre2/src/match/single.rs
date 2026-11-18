//! Opcodes that match one character or test a position, without repeats.
//! After the cases of `match()` in pcre2_match.c from `OP_ANY` to
//! `OP_NOTI`, from `OP_NOT_DIGIT` to `OP_VSPACE`, `OP_CLASS` and the
//! assertions from `OP_CIRC` to the word boundaries.

use super::engine::{
    Core, Flow, Frames, Matcher, Results, Stack, Step, StepResult, FAIL, MATCH_NOMATCH,
};
use super::hot::has_ctype;
use crate::code_unit::skip_continuation;
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, get_char_inc, get_char_len};
use crate::consts::*;
use crate::internal::*;
use crate::newline::NLTYPE_FIXED;
use crate::xclass::{is_hspace, is_vspace};

/// A failure that backtracks.
const NOMATCH: StepResult = Ok(Step::Return(MATCH_NOMATCH));

impl<U: CodeUnit, D: Frames + Results<U>> Core<'_, U, D> {
    /// Moves a position past the bytes that continue a UTF character,
    /// `ACROSSCHAR`.
    pub(super) fn across_char(&self, ptr: usize) -> usize {
        skip_continuation(self.subject, ptr, self.mb.end_subject)
    }

    /// Reads the character at the subject position and moves past it,
    /// `GETCHARINCTEST`. There must be a character.
    pub(super) fn next_char(&mut self, st: &mut Stack<'_>) -> u32 {
        let mut eptr = st.fr().eptr();
        let c = get_char_inc(self.subject, &mut eptr, self.utf);
        st.fm().set_eptr(eptr);
        c
    }

    /// Gives `Err` with a failure when the subject has no character left,
    /// after a check for a partial match.
    pub(super) fn need_char(&mut self, st: &mut Stack<'_>) -> Result<(), StepResult> {
        if st.fr().eptr() >= self.mb.end_subject {
            return Err(self
                .scheck_partial(st)
                .map(|()| Step::Return(MATCH_NOMATCH)));
        }
        Ok(())
    }

    /// The same for an opcode that gives its flow.
    pub(super) fn need_char_or_fail(&mut self, st: &Stack<'_>) -> Flow {
        if st.fr().eptr() >= self.mb.end_subject {
            self.scheck_partial(st)?;
            return FAIL;
        }
        Ok(())
    }

    /// `OP_ANY`, `OP_ALLANY` and `OP_ANYBYTE`.
    pub(super) fn any(&mut self, st: &mut Stack<'_>, op: u8) -> StepResult {
        let eptr = st.fr().eptr();
        if op == OP_ANY {
            if self.is_newline(eptr) {
                return NOMATCH;
            }
            // The first half of a CRLF at the end may become a newline.
            let nl = self.mb.newline;
            if self.mb.partial != 0
                && eptr + 1 == self.mb.end_subject
                && nl.nltype == NLTYPE_FIXED
                && nl.nllen == 2
                && self.subject[eptr].to_u32() == u32::from(nl.nl[0])
            {
                self.hit_end()?;
            }
        }
        if let Err(outcome) = self.need_char(st) {
            return outcome;
        }
        let mut eptr = eptr + 1;
        if self.utf && op != OP_ANYBYTE {
            eptr = self.across_char(eptr);
        }
        let mut frame = st.fm();
        frame.set_eptr(eptr);
        frame.add_ecode(1);
        Ok(Step::Next)
    }

    /// `OP_CHAR`, one character with its case. A failure leaves the
    /// position after the first byte that differs, as in the original,
    /// where the latest byte looked at counts for the match.
    pub(super) fn char(&mut self, st: &mut Stack<'_>) -> Flow {
        let ecode = st.fr().ecode() + 1;
        let eptr = st.fr().eptr();
        if self.utf {
            let (_, length) = get_char_len(self.code, ecode, true);
            if length > self.mb.end_subject - eptr {
                self.check_partial(st)?;
                return FAIL;
            }
            let pattern = self.units(ecode, length);
            let text = &self.subject[eptr..eptr + length];
            if let Some(differs) = pattern.iter().zip(text).position(|(a, b)| a != b) {
                st.fm().set_eptr(eptr + differs + 1);
                return FAIL;
            }
            let mut frame = st.fm();
            frame.set_ecode(ecode + length);
            frame.set_eptr(eptr + length);
            return Ok(());
        }
        if eptr >= self.mb.end_subject {
            self.scheck_partial(st)?;
            return FAIL;
        }
        if self.code.get(ecode) != Some(&self.subject[eptr]) {
            st.fm().set_eptr(eptr + 1);
            return FAIL;
        }
        let mut frame = st.fm();
        frame.set_ecode(ecode + 1);
        frame.set_eptr(eptr + 1);
        Ok(())
    }

    /// `OP_CHARI`, one character in either case. A character with more
    /// than two cases is compiled to a property instead.
    pub(super) fn chari(&mut self, st: &mut Stack<'_>) -> StepResult {
        if let Err(outcome) = self.need_char(st) {
            return outcome;
        }
        let ecode = st.fr().ecode() + 1;
        let eptr = st.fr().eptr();
        let cc = self.subject[eptr].to_u32();
        let (ecode, eptr) = if self.utf {
            let (fc, length) = get_char_len(self.code, ecode, true);
            if fc < 128 {
                // The other case of a character below 128 is below 128.
                if self.lcc(fc) != self.lcc(cc) {
                    return NOMATCH;
                }
                (ecode + 1, eptr + 1)
            } else {
                let mut after = eptr;
                let dc = get_char_inc(self.subject, &mut after, true);
                if dc != fc && dc != ucd_othercase(fc) {
                    st.fm().set_eptr(after);
                    return NOMATCH;
                }
                (ecode + length, after)
            }
        } else if self.ucp {
            // One character in a code unit, with the cases of Unicode.
            let fc = crate::reader::unit(self.code, ecode);
            let same = if fc < 128 {
                self.lcc(fc) == self.lcc(cc)
            } else {
                cc == fc || cc == ucd_othercase(fc)
            };
            if !same {
                return NOMATCH;
            }
            (ecode + 1, eptr + 1)
        } else {
            if self.lcc(crate::reader::unit(self.code, ecode)) != self.lcc(cc) {
                return NOMATCH;
            }
            (ecode + 1, eptr + 1)
        };
        let mut frame = st.fm();
        frame.set_ecode(ecode);
        frame.set_eptr(eptr);
        Ok(Step::Next)
    }

    /// `OP_NOT` and `OP_NOTI`, one character that is not the given one.
    pub(super) fn not(&mut self, st: &mut Stack<'_>, op: u8) -> StepResult {
        if let Err(outcome) = self.need_char(st) {
            return outcome;
        }
        let mut ecode = st.fr().ecode() + 1;
        let fc = self.next_char(st);
        let ch = if self.utf {
            get_char_inc(self.code, &mut ecode, true)
        } else {
            ecode += 1;
            crate::reader::unit(self.code, ecode - 1)
        };
        if ch == fc {
            return NOMATCH;
        }
        if op == OP_NOTI {
            let other = if (self.utf || self.ucp) && ch > 127 {
                ucd_othercase(ch)
            } else {
                self.fcc(ch)
            };
            if other == fc {
                return NOMATCH;
            }
        }
        st.fm().set_ecode(ecode);
        Ok(Step::Next)
    }

    /// The character types from `OP_NOT_DIGIT` to `OP_WORDCHAR`, which the
    /// tables define. Characters above 255 have none of the types.
    pub(super) fn char_type(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        self.need_char_or_fail(st)?;
        let fc = self.next_char(st);
        if !has_ctype(op, self.ctype_bits(fc)) {
            return FAIL;
        }
        st.fm().add_ecode(1);
        Ok(())
    }

    /// `OP_ANYNL`, a newline sequence of `\R`.
    pub(super) fn anynl(&mut self, st: &mut Stack<'_>) -> StepResult {
        if let Err(outcome) = self.need_char(st) {
            return outcome;
        }
        match self.next_char(st) {
            0x0d => {
                let eptr = st.fr().eptr();
                if eptr >= self.mb.end_subject {
                    self.scheck_partial(st)?;
                } else if self.subject[eptr].to_u32() == 0x0a {
                    st.fm().add_eptr(1);
                }
            }
            0x0a => {}
            0x0b | 0x0c | 0x85 | 0x2028 | 0x2029 => {
                if u32::from(self.mb.bsr_convention) == PCRE2_BSR_ANYCRLF {
                    return NOMATCH;
                }
            }
            _ => return NOMATCH,
        }
        st.fm().add_ecode(1);
        Ok(Step::Next)
    }

    /// `OP_NOT_HSPACE` to `OP_VSPACE`, horizontal and vertical space.
    pub(super) fn space(&mut self, st: &mut Stack<'_>, op: u8) -> StepResult {
        if let Err(outcome) = self.need_char(st) {
            return outcome;
        }
        let fc = self.next_char(st);
        let found = match op {
            OP_NOT_HSPACE | OP_HSPACE => is_hspace(fc),
            _ => is_vspace(fc),
        };
        if found != (op == OP_HSPACE || op == OP_VSPACE) {
            return NOMATCH;
        }
        st.fm().add_ecode(1);
        Ok(Step::Next)
    }

    /// The assertions of the start and the end of a line or of the
    /// subject.
    pub(super) fn anchor(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let eptr = st.fr().eptr();
        let moptions = self.mb.moptions;
        let ok = match op {
            OP_CIRC => eptr == 0 && moptions & PCRE2_NOTBOL == 0,
            OP_SOD => eptr == 0,
            OP_SOM => eptr == self.mb.start_offset,
            OP_DOLL if moptions & PCRE2_NOTEOL != 0 => false,
            OP_DOLL if self.mb.poptions & PCRE2_DOLLAR_ENDONLY == 0 => {
                return self.newline_or_end(st);
            }
            OP_DOLL | OP_EOD => {
                if eptr < self.mb.true_end_subject {
                    return FAIL;
                }
                self.hit_end()?;
                true
            }
            OP_EODN => return self.newline_or_end(st),
            OP_CIRCM => {
                // After a newline, unless it ends the subject.
                if moptions & PCRE2_NOTBOL != 0 && eptr == 0 {
                    false
                } else {
                    eptr == 0
                        || !((eptr == self.mb.end_subject
                            && self.mb.poptions & PCRE2_ALT_CIRCUMFLEX == 0)
                            || !self.was_newline(eptr))
                }
            }
            _ => {
                // OP_DOLLM, before any newline or at the end.
                if eptr < self.mb.end_subject {
                    if !self.is_newline(eptr) {
                        self.partial_crlf(eptr)?;
                        return FAIL;
                    }
                } else {
                    if moptions & PCRE2_NOTEOL != 0 {
                        return FAIL;
                    }
                    self.scheck_partial(st)?;
                }
                true
            }
        };
        if !ok {
            return FAIL;
        }
        st.fm().add_ecode(1);
        Ok(())
    }

    /// The end of the subject or a newline at its end, `OP_EODN` and
    /// `ASSERT_NL_OR_EOS` of the original.
    fn newline_or_end(&mut self, st: &mut Stack<'_>) -> Flow {
        let eptr = st.fr().eptr();
        let end = self.mb.true_end_subject;
        if eptr < end && (!self.is_newline(eptr) || eptr + self.mb.newline.nllen != end) {
            self.partial_crlf(eptr)?;
            return FAIL;
        }
        self.hit_end()?;
        st.fm().add_ecode(1);
        Ok(())
    }

    /// Notes a partial match when a CR at the end may start a CRLF.
    pub(super) fn partial_crlf(&mut self, eptr: usize) -> Result<(), i32> {
        let nl = self.mb.newline;
        if self.mb.partial != 0
            && eptr + 1 >= self.mb.end_subject
            && nl.nltype == NLTYPE_FIXED
            && nl.nllen == 2
            && self.subject[eptr].to_u32() == u32::from(nl.nl[0])
        {
            self.hit_end()?;
        }
        Ok(())
    }

    /// Tells whether a character is a word character for a word boundary.
    fn is_word(&self, c: u32, ucp: bool) -> bool {
        if ucp {
            let chartype = ucd_chartype(c);
            let category = ucd_category(c);
            category == UCP_L || category == UCP_N || chartype == UCP_MN || chartype == UCP_PC
        } else {
            c <= 255 && self.ctypes(c) & CTYPE_WORD != 0
        }
    }

    /// The word boundaries `\b` and `\B`, with the word characters of the
    /// tables or of Unicode. The earliest and the latest character looked
    /// at are noted.
    pub(super) fn word_boundary(&mut self, st: &mut Stack<'_>, op: u8) -> Flow {
        let ucp = op == OP_UCP_WORD_BOUNDARY || op == OP_NOT_UCP_WORD_BOUNDARY;
        let eptr = st.fr().eptr();
        let prev_is_word = if eptr == self.mb.check_subject {
            false
        } else {
            let mut lastptr = eptr - 1;
            if self.utf {
                lastptr = back_char(self.subject, lastptr);
            }
            let mut after = lastptr;
            let fc = get_char_inc(self.subject, &mut after, self.utf);
            if lastptr < self.mb.start_used_ptr {
                self.mb.start_used_ptr = lastptr;
            }
            self.is_word(fc, ucp)
        };

        let cur_is_word = if eptr >= self.mb.end_subject {
            self.scheck_partial(st)?;
            false
        } else {
            // After `\C` the position may be inside a character. The next
            // one starts after the bytes that continue it.
            let mut nextptr = eptr + 1;
            if self.utf {
                nextptr = self.across_char(nextptr);
            }
            let fc = get_char_inc(self.subject, &mut eptr.clone(), self.utf);
            if nextptr > self.mb.last_used_ptr {
                self.mb.last_used_ptr = nextptr;
            }
            self.is_word(fc, ucp)
        };

        let boundary = op == OP_WORD_BOUNDARY || op == OP_UCP_WORD_BOUNDARY;
        if (cur_is_word != prev_is_word) != boundary {
            return FAIL;
        }
        st.fm().add_ecode(1);
        Ok(())
    }
}

/// The helpers above for the opcodes that still reach the frames through
/// the matcher.
impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    pub(super) fn need_char(&mut self) -> Result<(), StepResult> {
        let (core, mut st) = self.view();
        core.need_char(&mut st)
    }

    pub(super) fn next_char(&mut self) -> u32 {
        let (core, mut st) = self.view();
        core.next_char(&mut st)
    }
}
