//! Classes of characters below 256 in a bitmap, possibly repeated. After
//! the case `OP_CLASS` of `match()` in pcre2_match.c.
//!
//! `OP_NCLASS` differs from `OP_CLASS` only for characters above 255, which
//! it matches.

use super::engine::*;
use super::repeat_char::{REPTYPE_MAX, REPTYPE_MIN, REPTYPE_POS, REP_MAX, REP_MIN, REP_TYP};
use crate::internal::*;
use crate::utf::{back_char, get_char_len};

impl Matcher<'_> {
    /// Tells whether a character is in the class of the current frame.
    fn in_class(&self, fc: u32) -> bool {
        if fc > 255 {
            return self.fr().op == OP_NCLASS;
        }
        let map = self.fr().locals.ptr;
        self.code[map + (fc / 8) as usize] & (1 << (fc & 7)) != 0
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

    /// `OP_CLASS` and `OP_NCLASS`, with the repeat that may follow.
    pub(super) fn class(&mut self) -> Outcome {
        let map = self.fr().ecode + 1;
        let mut ecode = map + 32;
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
        frame.locals.ptr = map;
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
        if reptype == REPTYPE_MIN {
            return Ok(self.try_rest(if self.utf { RM200 } else { RM23 }));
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
        Ok(self.try_rest(if self.utf { RM201 } else { RM24 }))
    }

    /// `RM23` and `RM200`, after a try of a minimizing class repeat.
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
        Ok(self.try_rest(if self.utf { RM200 } else { RM23 }))
    }

    /// `RM24` and `RM201`, after a try of a maximizing class repeat. The
    /// try at the start position is the last one.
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
