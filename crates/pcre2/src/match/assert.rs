//! Assertions, conditional groups and the moves back at the start of a
//! lookbehind. After the cases of `match()` in pcre2_match.c for
//! `OP_ASSERT` to `OP_ASSERTBACK_NOT`, `OP_COND`, `OP_REVERSE` and
//! `OP_VREVERSE`.
//!
//! A positive assertion that matches goes on in the frame of its closing,
//! which drops the backtracking points inside it. Its own frame sees only a
//! failure or an (*ACCEPT).

use super::engine::*;
use crate::code_unit::back_char;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::*;

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Takes the captures of the frame of an (*ACCEPT) in an assertion into
    /// the current frame.
    fn take_accepted_captures(&mut self) -> Result<(), i32> {
        let accepted = self.assert_accept_frame.ok_or(PCRE2_ERROR_INTERNAL)?;
        let offset_top = self.frame(accepted).offset_top();
        self.copy_offsets(accepted, self.f, 0..offset_top);
        self.fm().set_offset_top(offset_top);
        Ok(())
    }

    /// Tries a branch of an assertion. The code position is at the start of
    /// the assertion or at an alternation.
    fn assertion_branch(&self, start: usize, rm: u8, group: u32) -> Step {
        self.rmatch(start + self.op_length(start), rm, group)
    }

    /// `OP_ASSERT`, `OP_ASSERTBACK`, `OP_ASSERT_NA` and `OP_ASSERTBACK_NA`.
    pub(super) fn assert(&mut self) -> Step {
        self.assertion_branch(self.fr().ecode(), RM3, GF_NOCAPTURE)
    }

    /// `RM3`, after a branch of a positive assertion failed or accepted.
    /// (*THEN) does not reach outside an assertion.
    pub(super) fn assert_resume(&mut self, rrc: i32) -> StepResult {
        if rrc == MATCH_ACCEPT {
            self.take_accepted_captures()?;
            let accepted = self.assert_accept_frame.ok_or(PCRE2_ERROR_INTERNAL)?;
            let mark = self.frame(accepted).mark();
            self.fm().set_mark(mark);
            let after = self.after_group(self.fr().ecode());
            self.fm().set_ecode(after);
            return Ok(Step::Next);
        }
        if rrc != MATCH_NOMATCH && rrc != MATCH_THEN {
            return Ok(Step::Return(rrc));
        }
        let next = self.fr().ecode() + self.link(self.fr().ecode() + 1);
        self.fm().set_ecode(next);
        if self.op(next) != OP_ALT {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        Ok(self.assertion_branch(next, RM3, GF_NOCAPTURE))
    }

    /// `OP_ASSERT_NOT` and `OP_ASSERTBACK_NOT`.
    pub(super) fn assert_not(&mut self) -> Step {
        self.assertion_branch(self.fr().ecode(), RM4, GF_NOCAPTURE)
    }

    /// `RM4`, after a branch of a negative assertion. A branch that matches
    /// makes the assertion fail. A verb that forces a failure makes it
    /// succeed without the other branches.
    pub(super) fn assert_not_resume(&mut self, rrc: i32) -> Step {
        let ecode = self.fr().ecode();
        match rrc {
            MATCH_ACCEPT | MATCH_MATCH => Step::Return(MATCH_NOMATCH),
            MATCH_NOMATCH | MATCH_THEN => {
                let next = ecode + self.link(ecode + 1);
                if self.op(next) == OP_ALT {
                    self.fm().set_ecode(next);
                    return self.assertion_branch(next, RM4, GF_NOCAPTURE);
                }
                self.fm().set_ecode(next + 1 + U::LINK_SIZE);
                Step::Next
            }
            MATCH_COMMIT | MATCH_SKIP | MATCH_PRUNE => {
                let after = self.after_group(ecode);
                self.fm().set_ecode(after);
                Step::Next
            }
            _ => Step::Return(rrc),
        }
    }

    /// `OP_ASSERT_SCS`, a scan of a substring. The branches match inside
    /// the part of the subject that the first set group of the list at the
    /// start has captured, as if that part were the whole subject. The
    /// frame keeps the end of the subject, its true end, the options and
    /// the position from outside in `saved_end_subject`, `true_end_extra`,
    /// `saved_moptions` and `saved_eptr`.
    pub(super) fn assert_scs(&mut self) -> Step {
        let mut ecode = self.fr().ecode() + 1 + U::LINK_SIZE;
        let mut found = None;
        loop {
            if found.is_none() {
                found = match self.op(ecode) {
                    OP_CREF => Some(self.imm2(ecode + 1)).filter(|&n| self.is_set(n)),
                    OP_DNCREF => self.named_numbers(ecode).find(|&n| self.is_set(n)),
                    _ => break,
                };
            } else if !matches!(self.op(ecode), OP_CREF | OP_DNCREF) {
                break;
            }
            ecode += if self.op(ecode) == OP_CREF {
                1 + U::IMM2_SIZE
            } else {
                1 + 2 * U::IMM2_SIZE
            };
        }
        let Some(number) = found else {
            return Step::Return(MATCH_NOMATCH);
        };

        let at = 2 * number as usize - 2;
        let (start, end) = (self.offset(at), self.offset(at + 1));
        // A capture never ends before its start or after the subject.
        // Damaged code alone could lead here with one that does.
        if start > end || end > self.subject.len() {
            return Step::Return(MATCH_NOMATCH);
        }
        let end_subject = self.mb.end_subject;
        let true_end_extra = self.mb.true_end_subject.saturating_sub(end_subject);
        let moptions = self.mb.moptions;
        let mut frame = self.fm();
        let saved_eptr = frame.eptr();
        frame.set_eptr(start);
        let mut outside = frame.op_assert_scs();
        outside.set_saved_end_subject(end_subject);
        outside.set_saved_eptr(saved_eptr);
        outside.set_true_end_extra(true_end_extra);
        outside.set_saved_moptions(moptions);
        self.mb.end_subject = end;
        self.mb.true_end_subject = end;
        self.mb.moptions &= !PCRE2_NOTEOL;
        self.rmatch(ecode, RM38, GF_NOCAPTURE)
    }

    /// Puts back the end of the subject and the options from outside a
    /// scan of a substring.
    fn leave_scs(&mut self) {
        let outside = self.fr().op_assert_scs();
        let end_subject = outside.saved_end_subject();
        let true_end_subject = end_subject + outside.true_end_extra();
        let moptions = outside.saved_moptions();
        self.mb.end_subject = end_subject;
        self.mb.true_end_subject = true_end_subject;
        self.mb.moptions = moptions;
    }

    /// `RM38`, after a branch of a scan of a substring failed or accepted.
    /// A match that goes through the closing of the scan comes back here
    /// as well, after it left the scan.
    pub(super) fn assert_scs_resume(&mut self, rrc: i32) -> StepResult {
        if rrc == MATCH_ACCEPT {
            self.take_accepted_captures()?;
            let accepted = self.assert_accept_frame.ok_or(PCRE2_ERROR_INTERNAL)?;
            let mark = self.frame(accepted).mark();
            self.fm().set_mark(mark);
            self.leave_scs();
            let after = self.after_group(self.fr().ecode());
            let saved_eptr = self.fr().op_assert_scs().saved_eptr();
            let mut frame = self.fm();
            frame.set_ecode(after);
            frame.set_eptr(saved_eptr);
            return Ok(Step::Next);
        }
        if rrc != MATCH_NOMATCH && rrc != MATCH_THEN {
            self.leave_scs();
            return Ok(Step::Return(rrc));
        }
        let next = self.fr().ecode() + self.link(self.fr().ecode() + 1);
        self.fm().set_ecode(next);
        if self.op(next) != OP_ALT {
            self.leave_scs();
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        Ok(self.rmatch(next + 1 + U::LINK_SIZE, RM38, GF_NOCAPTURE))
    }

    /// `RM39`, after the rest of the pattern behind a scan of a substring.
    /// Backtracking goes into the scan, which works on the substring
    /// again. The original sets the true end of the subject to the end of
    /// the substring here.
    pub(super) fn scs_ket_resume(&mut self, rrc: i32) -> Step {
        let inside = self.fr().op_assert_scs().saved_end_subject();
        self.mb.end_subject = inside;
        self.mb.true_end_subject = inside;
        Step::Return(rrc)
    }

    /// Tells whether a capture group is set in the current frame.
    fn is_set(&self, number: u32) -> bool {
        let offset = (2 * number as usize).wrapping_sub(2);
        offset < self.fr().offset_top() && self.offset(offset) != PCRE2_UNSET
    }

    /// The numbers of the groups of a duplicated name, from the entry of
    /// the name table at the code position.
    fn named_numbers(&self, ecode: usize) -> impl Iterator<Item = u32> + '_ {
        let first = self.imm2(ecode + 1) as usize;
        let count = self.imm2(ecode + 1 + U::IMM2_SIZE) as usize;
        NameTable::of(*self.re).numbers(first, count)
    }

    /// `OP_COND` and `OP_SCOND`. The condition picks the first branch or
    /// the second one, which may be absent.
    pub(super) fn cond(&mut self) -> StepResult {
        let start = self.fr().ecode();
        // The way to the second branch, from the condition.
        let mut length = self.link(start + 1);
        if self.op(start + length) != OP_ALT {
            length = length.saturating_sub(1 + U::LINK_SIZE);
        }
        let mut ecode = start + 1 + U::LINK_SIZE;
        self.fm().set_ecode(ecode);

        // An automatic or a written callout can stand before the condition.
        // The way to the second branch stays the same.
        if matches!(self.op(ecode), OP_CALLOUT | OP_CALLOUT_STR) {
            let (rc, callout_length) = self.do_callout();
            if rc > 0 {
                return Ok(Step::Return(MATCH_NOMATCH));
            }
            if rc < 0 {
                return Ok(Step::Return(rc));
            }
            ecode += callout_length;
            length = length.saturating_sub(callout_length);
            self.fm().set_ecode(ecode);
        }

        let current_recurse = self.fr().current_recurse();
        let condition = match self.op(ecode) {
            OP_RREF => {
                let number = self.imm2(ecode + 1);
                current_recurse != RECURSE_UNSET
                    && (number == RREF_ANY || number == current_recurse)
            }
            OP_DNRREF => {
                current_recurse != RECURSE_UNSET
                    && self.named_numbers(ecode).any(|n| n == current_recurse)
            }
            OP_CREF => self.is_set(self.imm2(ecode + 1)),
            OP_DNCREF => self.named_numbers(ecode).any(|number| self.is_set(number)),
            OP_FALSE | OP_FAIL => false,
            OP_TRUE => true,
            assertion => {
                let mut frame = self.fm();
                frame.set_byte1(u8::from(
                    assertion == OP_ASSERT || assertion == OP_ASSERTBACK,
                ));
                let mut state = frame.op_cond();
                state.set_start_branch(ecode);
                state.set_length(length);
                return Ok(self.assertion_branch(ecode, RM5, GF_CONDASSERT));
            }
        };
        Ok(self.choose_branch(condition, length))
    }

    /// Goes on with the branch of a conditional group that the condition
    /// picks. A repeated group that may match an empty string starts a
    /// frame, so that its start is known at its closing.
    fn choose_branch(&mut self, condition: bool, length: usize) -> Step {
        let ecode = self.fr().ecode();
        let next = if condition {
            ecode + self.op_length(ecode)
        } else {
            ecode + length
        };
        self.fm().set_ecode(next);
        if self.fr().op() == OP_SCOND {
            return self.rmatch(next, RM35, GF_NOCAPTURE);
        }
        Step::Next
    }

    /// `RM5`, after a branch of an assertion that is a condition.
    pub(super) fn cond_resume(&mut self, rrc: i32) -> StepResult {
        let positive = self.fr().byte1() != 0;
        let condition = match rrc {
            MATCH_ACCEPT => {
                self.take_accepted_captures()?;
                positive
            }
            MATCH_MATCH => positive,
            MATCH_NOMATCH | MATCH_THEN => {
                let branch = self.fr().op_cond().start_branch();
                let next = branch + self.link(branch + 1);
                if self.op(next) == OP_ALT {
                    self.fm().op_cond().set_start_branch(next);
                    return Ok(self.assertion_branch(next, RM5, GF_CONDASSERT));
                }
                !positive
            }
            MATCH_COMMIT | MATCH_SKIP | MATCH_PRUNE => !positive,
            _ => return Ok(Step::Return(rrc)),
        };
        // A true condition goes on after the assertion.
        if condition {
            let end = self.group_end(self.fr().ecode());
            self.fm().set_ecode(end);
        }
        let length = self.fr().op_cond().length();
        Ok(self.choose_branch(condition, length))
    }

    /// `RM35`, after a repeated conditional group. Its result goes back.
    pub(super) fn scond_resume(&mut self, rrc: i32) -> Step {
        Step::Return(rrc)
    }

    /// `OP_REVERSE` moves back by the fixed length of a branch of a
    /// lookbehind. In UTF mode the length counts characters.
    pub(super) fn reverse(&mut self) -> Step {
        let ecode = self.fr().ecode();
        let number = self.imm2(ecode + 1) as usize;
        let mut eptr = self.fr().eptr();
        if self.utf {
            for _ in 0..number {
                if eptr <= self.mb.check_subject {
                    self.fm().set_eptr(eptr);
                    return Step::Return(MATCH_NOMATCH);
                }
                eptr = back_char(self.subject, eptr - 1);
            }
        } else {
            if number > eptr {
                return Step::Return(MATCH_NOMATCH);
            }
            eptr -= number;
        }
        if eptr < self.mb.start_used_ptr {
            self.mb.start_used_ptr = eptr;
        }
        let mut frame = self.fm();
        frame.set_eptr(eptr);
        frame.set_ecode(ecode + 1 + U::IMM2_SIZE);
        Step::Next
    }

    /// `OP_VREVERSE` moves back by the greatest length of a branch of a
    /// lookbehind and tries the branch from there, then from each position
    /// forward up to the least length.
    pub(super) fn vreverse(&mut self) -> Step {
        let ecode = self.fr().ecode();
        let min = self.imm2(ecode + 1);
        let mut max = self.imm2(ecode + 1 + U::IMM2_SIZE);
        let mut eptr = self.fr().eptr();
        if self.utf {
            for i in 0..max {
                if eptr <= self.mb.check_subject {
                    if i < min {
                        self.fm().set_eptr(eptr);
                        return Step::Return(MATCH_NOMATCH);
                    }
                    max = i;
                    break;
                }
                eptr = back_char(self.subject, eptr - 1);
            }
        } else {
            let available = eptr.min(65535) as u32;
            if min > available {
                return Step::Return(MATCH_NOMATCH);
            }
            max = max.min(available);
            eptr -= max as usize;
        }
        let mut frame = self.fm();
        frame.set_eptr(eptr);
        let mut counts = frame.op_vreverse();
        counts.set_min(min);
        counts.set_max(max);
        self.rmatch(ecode + 1 + 2 * U::IMM2_SIZE, RM37, 0)
    }

    /// `RM37`, after a try of a branch of a lookbehind of varying length.
    pub(super) fn vreverse_resume(&mut self, rrc: i32) -> Step {
        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        let mut counts = self.fm().op_vreverse();
        let max = counts.max();
        if max <= counts.min() {
            return Step::Return(MATCH_NOMATCH);
        }
        counts.set_max(max - 1);
        let mut eptr = self.fr().eptr() + 1;
        if self.utf {
            eptr = self.across_char(eptr);
        }
        self.fm().set_eptr(eptr);
        self.rmatch(self.fr().ecode() + 1 + 2 * U::IMM2_SIZE, RM37, 0)
    }
}
