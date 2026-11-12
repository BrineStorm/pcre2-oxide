//! Opcodes that match one character or test a position, without repeats.
//! After the cases of `match()` in pcre2_match.c from `OP_ANY` to
//! `OP_NOTI`, from `OP_NOT_DIGIT` to `OP_VSPACE`, `OP_CLASS` and the
//! assertions from `OP_CIRC` to the word boundaries.

use super::engine::{Matcher, Outcome, Step, MATCH_NOMATCH};
use crate::consts::*;
use crate::internal::*;
use crate::newline::NLTYPE_FIXED;
use crate::utf::{get_char_inc, get_char_len};
use crate::xclass::{is_hspace, is_vspace};

/// A failure that backtracks.
const NOMATCH: Outcome = Ok(Step::Return(MATCH_NOMATCH));

impl Matcher<'_> {
    /// Moves a position past the bytes that continue a UTF character,
    /// `ACROSSCHAR`.
    fn across_char(&self, mut ptr: usize) -> usize {
        while ptr < self.mb.end_subject && self.subject[ptr] & 0xc0 == 0x80 {
            ptr += 1;
        }
        ptr
    }

    /// Reads the character at the subject position and moves past it,
    /// `GETCHARINCTEST`. There must be a character.
    fn next_char(&mut self) -> u32 {
        let mut eptr = self.fr().eptr;
        let c = get_char_inc(self.subject, &mut eptr, self.utf);
        self.fm().eptr = eptr;
        c
    }

    /// Gives `Err` with a failure when the subject has no character left,
    /// after a check for a partial match.
    fn need_char(&mut self) -> Result<(), Outcome> {
        if self.fr().eptr >= self.mb.end_subject {
            return Err(self.scheck_partial().map(|()| Step::Return(MATCH_NOMATCH)));
        }
        Ok(())
    }

    /// `OP_ANY`, `OP_ALLANY` and `OP_ANYBYTE`.
    pub(super) fn any(&mut self, op: u8) -> Outcome {
        let eptr = self.fr().eptr;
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
                && self.subject[eptr] == nl.nl[0]
            {
                self.hit_end()?;
            }
        }
        if let Err(outcome) = self.need_char() {
            return outcome;
        }
        let mut eptr = eptr + 1;
        if self.utf && op != OP_ANYBYTE {
            eptr = self.across_char(eptr);
        }
        let frame = self.fm();
        frame.eptr = eptr;
        frame.ecode += 1;
        Ok(Step::Next)
    }

    /// `OP_CHAR`, one character with its case. A failure leaves the
    /// position after the first byte that differs, as in the original,
    /// where the latest byte looked at counts for the match.
    pub(super) fn char(&mut self) -> Outcome {
        let ecode = self.fr().ecode + 1;
        let eptr = self.fr().eptr;
        if self.utf {
            let (_, length) = get_char_len(self.code, ecode, true);
            if length > self.mb.end_subject - eptr {
                self.check_partial()?;
                return NOMATCH;
            }
            let pattern = &self.code[ecode..ecode + length];
            let text = &self.subject[eptr..eptr + length];
            if let Some(differs) = pattern.iter().zip(text).position(|(a, b)| a != b) {
                self.fm().eptr = eptr + differs + 1;
                return NOMATCH;
            }
            let frame = self.fm();
            frame.ecode = ecode + length;
            frame.eptr = eptr + length;
            return Ok(Step::Next);
        }
        if eptr >= self.mb.end_subject {
            self.scheck_partial()?;
            return NOMATCH;
        }
        if self.code[ecode] != self.subject[eptr] {
            self.fm().eptr = eptr + 1;
            return NOMATCH;
        }
        let frame = self.fm();
        frame.ecode = ecode + 1;
        frame.eptr = eptr + 1;
        Ok(Step::Next)
    }

    /// `OP_CHARI`, one character in either case. A character with more
    /// than two cases is compiled to a property instead.
    pub(super) fn chari(&mut self) -> Outcome {
        if let Err(outcome) = self.need_char() {
            return outcome;
        }
        let ecode = self.fr().ecode + 1;
        let eptr = self.fr().eptr;
        let cc = self.subject[eptr];
        let (ecode, eptr) = if self.utf {
            let (fc, length) = get_char_len(self.code, ecode, true);
            if fc < 128 {
                // The other case of a character below 128 is below 128.
                if self.lcc(fc as u8) != self.lcc(cc) {
                    return NOMATCH;
                }
                (ecode + 1, eptr + 1)
            } else {
                let mut after = eptr;
                let dc = get_char_inc(self.subject, &mut after, true);
                if dc != fc && dc != ucd_othercase(fc) {
                    self.fm().eptr = after;
                    return NOMATCH;
                }
                (ecode + length, after)
            }
        } else if self.ucp {
            // One character in a code unit, with the cases of Unicode.
            let fc = self.code[ecode];
            let same = if fc < 128 {
                self.lcc(fc) == self.lcc(cc)
            } else {
                cc == fc || u32::from(cc) == ucd_othercase(u32::from(fc))
            };
            if !same {
                return NOMATCH;
            }
            (ecode + 1, eptr + 1)
        } else {
            if self.lcc(self.code[ecode]) != self.lcc(cc) {
                return NOMATCH;
            }
            (ecode + 1, eptr + 1)
        };
        let frame = self.fm();
        frame.ecode = ecode;
        frame.eptr = eptr;
        Ok(Step::Next)
    }

    /// `OP_NOT` and `OP_NOTI`, one character that is not the given one.
    pub(super) fn not(&mut self, op: u8) -> Outcome {
        if let Err(outcome) = self.need_char() {
            return outcome;
        }
        let mut ecode = self.fr().ecode + 1;
        let fc = self.next_char();
        let ch = if self.utf {
            get_char_inc(self.code, &mut ecode, true)
        } else {
            ecode += 1;
            u32::from(self.code[ecode - 1])
        };
        if ch == fc {
            return NOMATCH;
        }
        if op == OP_NOTI {
            let other = if (self.utf || self.ucp) && ch > 127 {
                ucd_othercase(ch)
            } else {
                u32::from(self.fcc(ch as u8))
            };
            if other == fc {
                return NOMATCH;
            }
        }
        self.fm().ecode = ecode;
        Ok(Step::Next)
    }

    /// `OP_CLASS` and `OP_NCLASS`, a class of characters below 256 in a
    /// bitmap. Repeats of a varying count come later.
    pub(super) fn class(&mut self, op: u8) -> Outcome {
        let map = self.fr().ecode + 1;
        let mut ecode = map + 32;
        let (min, max) = match self.code[ecode] {
            OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                let min = self.imm2(ecode + 1);
                let max = self.imm2(ecode + 1 + IMM2_SIZE);
                ecode += 1 + 2 * IMM2_SIZE;
                (min, max)
            }
            OP_CRSTAR..=OP_CRPOSQUERY => return Err(ERROR_MATCH_NOT_IMPLEMENTED),
            _ => (1, 1),
        };
        if min != max {
            return Err(ERROR_MATCH_NOT_IMPLEMENTED);
        }
        for _ in 0..min {
            if let Err(outcome) = self.need_char() {
                return outcome;
            }
            let fc = self.next_char();
            let inside = if fc > 255 {
                op == OP_NCLASS
            } else {
                self.code[map + (fc / 8) as usize] & (1 << (fc & 7)) != 0
            };
            if !inside {
                return NOMATCH;
            }
        }
        self.fm().ecode = ecode;
        Ok(Step::Next)
    }

    /// The character types from `OP_NOT_DIGIT` to `OP_WORDCHAR`, which the
    /// tables define. Characters above 255 have none of the types.
    pub(super) fn char_type(&mut self, op: u8) -> Outcome {
        if let Err(outcome) = self.need_char() {
            return outcome;
        }
        let fc = self.next_char();
        let bit = match op {
            OP_NOT_DIGIT | OP_DIGIT => CTYPE_DIGIT,
            OP_NOT_WHITESPACE | OP_WHITESPACE => CTYPE_SPACE,
            _ => CTYPE_WORD,
        };
        let has_type = fc <= 255 && self.ctypes(fc) & bit != 0;
        // The opcodes come in pairs, the negated one first.
        if has_type != ((op - OP_NOT_DIGIT) % 2 == 1) {
            return NOMATCH;
        }
        self.fm().ecode += 1;
        Ok(Step::Next)
    }

    /// `OP_ANYNL`, a newline sequence of `\R`.
    pub(super) fn anynl(&mut self) -> Outcome {
        if let Err(outcome) = self.need_char() {
            return outcome;
        }
        match self.next_char() {
            0x0d => {
                let eptr = self.fr().eptr;
                if eptr >= self.mb.end_subject {
                    self.scheck_partial()?;
                } else if self.subject[eptr] == b'\n' {
                    self.fm().eptr += 1;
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
        self.fm().ecode += 1;
        Ok(Step::Next)
    }

    /// `OP_NOT_HSPACE` to `OP_VSPACE`, horizontal and vertical space.
    pub(super) fn space(&mut self, op: u8) -> Outcome {
        if let Err(outcome) = self.need_char() {
            return outcome;
        }
        let fc = self.next_char();
        let found = match op {
            OP_NOT_HSPACE | OP_HSPACE => is_hspace(fc),
            _ => is_vspace(fc),
        };
        if found != (op == OP_HSPACE || op == OP_VSPACE) {
            return NOMATCH;
        }
        self.fm().ecode += 1;
        Ok(Step::Next)
    }

    /// The assertions of the start and the end of a line or of the
    /// subject.
    pub(super) fn anchor(&mut self, op: u8) -> Outcome {
        let eptr = self.fr().eptr;
        let moptions = self.mb.moptions;
        let ok = match op {
            OP_CIRC => eptr == 0 && moptions & PCRE2_NOTBOL == 0,
            OP_SOD => eptr == 0,
            OP_SOM => eptr == self.mb.start_offset,
            OP_DOLL if moptions & PCRE2_NOTEOL != 0 => false,
            OP_DOLL if self.mb.poptions & PCRE2_DOLLAR_ENDONLY == 0 => {
                return self.newline_or_end();
            }
            OP_DOLL | OP_EOD => {
                if eptr < self.mb.true_end_subject {
                    return NOMATCH;
                }
                self.hit_end()?;
                true
            }
            OP_EODN => return self.newline_or_end(),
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
                        return NOMATCH;
                    }
                } else {
                    if moptions & PCRE2_NOTEOL != 0 {
                        return NOMATCH;
                    }
                    self.scheck_partial()?;
                }
                true
            }
        };
        if !ok {
            return NOMATCH;
        }
        self.fm().ecode += 1;
        Ok(Step::Next)
    }

    /// The end of the subject or a newline at its end, `OP_EODN` and
    /// `ASSERT_NL_OR_EOS` of the original.
    fn newline_or_end(&mut self) -> Outcome {
        let eptr = self.fr().eptr;
        let end = self.mb.true_end_subject;
        if eptr < end && (!self.is_newline(eptr) || eptr != end - self.mb.newline.nllen) {
            self.partial_crlf(eptr)?;
            return NOMATCH;
        }
        self.hit_end()?;
        self.fm().ecode += 1;
        Ok(Step::Next)
    }

    /// Notes a partial match when a CR at the end may start a CRLF.
    fn partial_crlf(&mut self, eptr: usize) -> Result<(), i32> {
        let nl = self.mb.newline;
        if self.mb.partial != 0
            && eptr + 1 >= self.mb.end_subject
            && nl.nltype == NLTYPE_FIXED
            && nl.nllen == 2
            && self.subject[eptr] == nl.nl[0]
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
    pub(super) fn word_boundary(&mut self, op: u8) -> Outcome {
        let ucp = op == OP_UCP_WORD_BOUNDARY || op == OP_NOT_UCP_WORD_BOUNDARY;
        let eptr = self.fr().eptr;
        let prev_is_word = if eptr == self.mb.check_subject {
            false
        } else {
            let mut lastptr = eptr - 1;
            if self.utf {
                lastptr = crate::utf::back_char(self.subject, lastptr);
            }
            let mut after = lastptr;
            let fc = get_char_inc(self.subject, &mut after, self.utf);
            if lastptr < self.mb.start_used_ptr {
                self.mb.start_used_ptr = lastptr;
            }
            self.is_word(fc, ucp)
        };

        let cur_is_word = if eptr >= self.mb.end_subject {
            self.scheck_partial()?;
            false
        } else {
            let mut nextptr = eptr;
            let fc = get_char_inc(self.subject, &mut nextptr, self.utf);
            if nextptr > self.mb.last_used_ptr {
                self.mb.last_used_ptr = nextptr;
            }
            self.is_word(fc, ucp)
        };

        let boundary = op == OP_WORD_BOUNDARY || op == OP_UCP_WORD_BOUNDARY;
        if (cur_is_word != prev_is_word) != boundary {
            return NOMATCH;
        }
        self.fm().ecode += 1;
        Ok(Step::Next)
    }
}
