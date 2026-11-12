//! Classes of characters, possibly repeated. After the cases `OP_CLASS`,
//! `OP_XCLASS` and `OP_ECLASS` of `match()` in pcre2_match.c, which differ
//! only in the test of a character.
//!
//! `OP_CLASS` and `OP_NCLASS` have a bitmap for the characters below 256.
//! `OP_NCLASS` differs from `OP_CLASS` only for characters above 255, which
//! it matches. `OP_XCLASS` has characters above 255 and properties, and
//! `OP_ECLASS` has classes with set operators.

use super::engine::*;
use super::repeat_char::{REPTYPE_MAX, REPTYPE_MIN, REPTYPE_POS, REP_MAX, REP_MIN, REP_TYP};
use crate::config::LINK_SIZE;
use crate::internal::*;
use crate::utf::{back_char, get_char_len};
use crate::xclass::{eclass, xclass};

impl Matcher<'_> {
    /// Tells whether a character is in the class of the current frame. The
    /// data of the class starts at `locals.ptr` and has `locals.size`
    /// bytes. The lists of characters of an extended class end where the
    /// code starts, like the name table of the port does.
    fn in_class(&self, fc: u32) -> bool {
        let frame = self.fr();
        let data = frame.locals.ptr;
        match frame.op {
            OP_XCLASS | OP_ECLASS => {
                let data = &self.code[data..data + frame.locals.size];
                let char_lists = &self.re.name_table;
                if frame.op == OP_XCLASS {
                    xclass(fc, data, char_lists)
                } else {
                    eclass(fc, data, char_lists)
                }
            }
            op if fc > 255 => op == OP_NCLASS,
            _ => self.code[data + (fc / 8) as usize] & (1 << (fc & 7)) != 0,
        }
    }

    /// The places where a minimizing and a maximizing repeat of the class
    /// of the current frame resume, with the numbers of the original.
    fn class_resumes(&self) -> (u8, u8) {
        match self.fr().op {
            OP_XCLASS => (RM100, RM101),
            OP_ECLASS => (RM102, RM103),
            _ if self.utf => (RM200, RM201),
            _ => (RM23, RM24),
        }
    }

    /// One character of the least count, or of a minimizing repeat. Gives
    /// the outcome of a failure.
    fn class_step(&mut self) -> Option<Outcome> {
        if self.fr().eptr >= self.mb.end_subject {
            return Some(self.scheck_partial().map(|()| Step::Return(MATCH_NOMATCH)));
        }
        let fc = self.next_char();
        (!self.in_class(fc)).then_some(Ok(Step::Return(MATCH_NOMATCH)))
    }

    /// `OP_CLASS`, `OP_NCLASS`, `OP_XCLASS` and `OP_ECLASS`, with the
    /// repeat that may follow.
    pub(super) fn class(&mut self) -> Outcome {
        let start = self.fr().ecode;
        let (data, end) = match self.op_at(start) {
            // The item has its length after the opcode.
            OP_XCLASS | OP_ECLASS => (start + 1 + LINK_SIZE, start + self.link(start + 1)),
            _ => (start + 1, start + 1 + 32),
        };
        let mut ecode = end;
        let repeat = self.op_at(ecode);
        let (min, max, reptype) = match repeat {
            OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                let min = self.imm2(ecode + 1);
                let max = match self.imm2(ecode + 1 + IMM2_SIZE) {
                    0 => u32::MAX,
                    max => max,
                };
                ecode += 1 + 2 * IMM2_SIZE;
                (min, max, REP_TYP[usize::from(repeat - OP_CRSTAR)])
            }
            OP_CRSTAR..=OP_CRPOSQUERY => {
                ecode += 1;
                let kind = usize::from(repeat - OP_CRSTAR);
                (REP_MIN[kind], REP_MAX[kind], REP_TYP[kind])
            }
            _ => (1, 1, REPTYPE_MAX),
        };
        let frame = self.fm();
        frame.ecode = ecode;
        frame.locals.ptr = data;
        frame.locals.size = end.saturating_sub(data);
        frame.locals.min = min;
        frame.locals.max = max;

        for _ in 0..min {
            if let Some(outcome) = self.class_step() {
                return outcome;
            }
        }
        if min == max {
            return Ok(Step::Next);
        }
        let (min_resume, max_resume) = self.class_resumes();
        if reptype == REPTYPE_MIN {
            return Ok(self.try_rest(min_resume));
        }

        self.fm().locals.start_eptr = self.fr().eptr;
        for _ in min..max {
            let eptr = self.fr().eptr;
            if eptr >= self.mb.end_subject {
                self.scheck_partial()?;
                break;
            }
            let (fc, length) = get_char_len(self.subject, eptr, self.utf);
            if !self.in_class(fc) {
                break;
            }
            self.fm().eptr += length;
        }
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        // Unlike the repeats of a character, the last try takes a frame.
        Ok(self.try_rest(max_resume))
    }

    /// `RM23`, `RM100`, `RM102` and `RM200`, after a try of a minimizing
    /// class repeat.
    pub(super) fn class_min_resume(&mut self, rrc: i32) -> Outcome {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !self.count_up() {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        if let Some(outcome) = self.class_step() {
            return outcome;
        }
        Ok(self.try_rest(self.class_resumes().0))
    }

    /// `RM24`, `RM101`, `RM103` and `RM201`, after a try of a maximizing
    /// class repeat. The try at the start position is the last one.
    pub(super) fn class_max_resume(&mut self, rm: u8, rrc: i32) -> Step {
        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        let eptr = self.fr().eptr;
        if eptr <= self.fr().locals.start_eptr {
            return Step::Return(MATCH_NOMATCH);
        }
        self.fm().eptr = if self.utf {
            back_char(self.subject, eptr - 1)
        } else {
            eptr - 1
        };
        self.try_rest(rm)
    }
}
