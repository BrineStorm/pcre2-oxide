//! Assertions, conditional groups and the moves back at the start of a
//! lookbehind. After the cases of `match()` in pcre2_match.c for
//! `OP_ASSERT` to `OP_ASSERTBACK_NOT`, `OP_COND`, `OP_REVERSE` and
//! `OP_VREVERSE`.
//!
//! A positive assertion that matches goes on in the frame of its closing,
//! which drops the backtracking points inside it. Its own frame sees only a
//! failure or an (*ACCEPT).

use super::engine::*;
use crate::config::LINK_SIZE;
use crate::consts::*;
use crate::internal::*;
use crate::utf::back_char;

/// The condition of a group that tests for any recursion.
const RREF_ANY: u32 = 0xffff;

impl Matcher<'_> {
    /// Takes the captures of the frame of an (*ACCEPT) in an assertion into
    /// the current frame.
    fn take_accepted_captures(&mut self) -> Result<(), i32> {
        let accepted = self.assert_accept_frame.ok_or(PCRE2_ERROR_INTERNAL)?;
        let offset_top = self.frames[accepted].offset_top;
        let from = self.ovec(accepted).start;
        let to = self.ovec(self.f).start;
        self.ovectors.copy_within(from..from + offset_top, to);
        self.fm().offset_top = offset_top;
        Ok(())
    }

    /// Tries a branch of an assertion. The code position is at the start of
    /// the assertion or at an alternation.
    fn assertion_branch(&self, start: usize, rm: u8, group: u32) -> Step {
        Step::Recurse {
            ecode: start + OP_LENGTHS[usize::from(self.op_at(start))],
            rm,
            group,
        }
    }

    /// `OP_ASSERT`, `OP_ASSERTBACK`, `OP_ASSERT_NA` and `OP_ASSERTBACK_NA`.
    pub(super) fn assert(&mut self) -> Step {
        self.assertion_branch(self.fr().ecode, RM3, GF_NOCAPTURE)
    }

    /// `RM3`, after a branch of a positive assertion failed or accepted.
    /// (*THEN) does not reach outside an assertion.
    pub(super) fn assert_resume(&mut self, rrc: i32) -> Outcome {
        if rrc == MATCH_ACCEPT {
            self.take_accepted_captures()?;
            let accepted = self.assert_accept_frame.ok_or(PCRE2_ERROR_INTERNAL)?;
            self.fm().mark = self.frames[accepted].mark;
            self.fm().ecode = self.after_group(self.fr().ecode);
            return Ok(Step::Next);
        }
        if rrc != MATCH_NOMATCH && rrc != MATCH_THEN {
            return Ok(Step::Return(rrc));
        }
        let next = self.fr().ecode + self.link(self.fr().ecode + 1);
        self.fm().ecode = next;
        if self.op_at(next) != OP_ALT {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        Ok(self.assertion_branch(next, RM3, GF_NOCAPTURE))
    }

    /// `OP_ASSERT_NOT` and `OP_ASSERTBACK_NOT`.
    pub(super) fn assert_not(&mut self) -> Step {
        self.assertion_branch(self.fr().ecode, RM4, GF_NOCAPTURE)
    }

    /// `RM4`, after a branch of a negative assertion. A branch that matches
    /// makes the assertion fail. A verb that forces a failure makes it
    /// succeed without the other branches.
    pub(super) fn assert_not_resume(&mut self, rrc: i32) -> Step {
        let ecode = self.fr().ecode;
        match rrc {
            MATCH_ACCEPT | MATCH_MATCH => Step::Return(MATCH_NOMATCH),
            MATCH_NOMATCH | MATCH_THEN => {
                let next = ecode + self.link(ecode + 1);
                if self.op_at(next) == OP_ALT {
                    self.fm().ecode = next;
                    return self.assertion_branch(next, RM4, GF_NOCAPTURE);
                }
                self.fm().ecode = next + 1 + LINK_SIZE;
                Step::Next
            }
            MATCH_COMMIT | MATCH_SKIP | MATCH_PRUNE => {
                self.fm().ecode = self.after_group(ecode);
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
    /// `saved_moptions` and `start_eptr`.
    pub(super) fn assert_scs(&mut self) -> Step {
        let mut ecode = self.fr().ecode + 1 + LINK_SIZE;
        let mut found = None;
        loop {
            if found.is_none() {
                found = match self.op_at(ecode) {
                    OP_CREF => Some(self.imm2(ecode + 1)).filter(|&n| self.is_set(n)),
                    OP_DNCREF => self.named_numbers(ecode).find(|&n| self.is_set(n)),
                    _ => break,
                };
            } else if !matches!(self.op_at(ecode), OP_CREF | OP_DNCREF) {
                break;
            }
            ecode += if self.op_at(ecode) == OP_CREF {
                1 + IMM2_SIZE
            } else {
                1 + 2 * IMM2_SIZE
            };
        }
        let Some(number) = found else {
            return Step::Return(MATCH_NOMATCH);
        };

        let at = self.ovec(self.f).start + 2 * number as usize - 2;
        let (start, end) = (self.ovectors[at], self.ovectors[at + 1]);
        let outside = Locals {
            saved_end_subject: self.mb.end_subject,
            true_end_extra: self.mb.true_end_subject.saturating_sub(self.mb.end_subject),
            saved_moptions: self.mb.moptions,
            start_eptr: self.fr().eptr,
            ..Locals::default()
        };
        let frame = self.fm();
        frame.locals = outside;
        frame.eptr = start;
        self.mb.end_subject = end;
        self.mb.true_end_subject = end;
        self.mb.moptions &= !PCRE2_NOTEOL;
        Step::Recurse {
            ecode,
            rm: RM38,
            group: GF_NOCAPTURE,
        }
    }

    /// Puts back the end of the subject and the options from outside a
    /// scan of a substring.
    fn leave_scs(&mut self) {
        let outside = self.fr().locals;
        self.mb.end_subject = outside.saved_end_subject;
        self.mb.true_end_subject = outside.saved_end_subject + outside.true_end_extra;
        self.mb.moptions = outside.saved_moptions;
    }

    /// `RM38`, after a branch of a scan of a substring failed or accepted.
    /// A match that goes through the closing of the scan comes back here
    /// as well, after it left the scan.
    pub(super) fn assert_scs_resume(&mut self, rrc: i32) -> Outcome {
        if rrc == MATCH_ACCEPT {
            self.take_accepted_captures()?;
            let accepted = self.assert_accept_frame.ok_or(PCRE2_ERROR_INTERNAL)?;
            self.fm().mark = self.frames[accepted].mark;
            self.leave_scs();
            let frame = *self.fr();
            let after = self.after_group(frame.ecode);
            let current = self.fm();
            current.ecode = after;
            current.eptr = frame.locals.start_eptr;
            return Ok(Step::Next);
        }
        if rrc != MATCH_NOMATCH && rrc != MATCH_THEN {
            self.leave_scs();
            return Ok(Step::Return(rrc));
        }
        let next = self.fr().ecode + self.link(self.fr().ecode + 1);
        self.fm().ecode = next;
        if self.op_at(next) != OP_ALT {
            self.leave_scs();
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        Ok(Step::Recurse {
            ecode: next + 1 + LINK_SIZE,
            rm: RM38,
            group: GF_NOCAPTURE,
        })
    }

    /// `RM39`, after the rest of the pattern behind a scan of a substring.
    /// Backtracking goes into the scan, which works on the substring
    /// again. The original sets the true end of the subject to the end of
    /// the substring here.
    pub(super) fn scs_ket_resume(&mut self, rrc: i32) -> Step {
        let inside = self.fr().locals.saved_end_subject;
        self.mb.end_subject = inside;
        self.mb.true_end_subject = inside;
        Step::Return(rrc)
    }

    /// Tells whether a capture group is set in the current frame.
    fn is_set(&self, number: u32) -> bool {
        let offset = (2 * number as usize).wrapping_sub(2);
        offset < self.fr().offset_top
            && self.ovectors[self.ovec(self.f).start + offset] != PCRE2_UNSET
    }

    /// The numbers of the groups of a duplicated name, from the entry of
    /// the name table at the code position.
    fn named_numbers(&self, ecode: usize) -> impl Iterator<Item = u32> + '_ {
        let entry_size = usize::from(self.re.name_entry_size);
        let first = self.imm2(ecode + 1) as usize * entry_size;
        let count = self.imm2(ecode + 1 + IMM2_SIZE) as usize;
        let table = &self.re.name_table;
        (0..count)
            .map(move |i| first + i * entry_size)
            .filter(move |&slot| slot + 1 < table.len())
            .map(move |slot| u32::from(table[slot]) << 8 | u32::from(table[slot + 1]))
    }

    /// `OP_COND` and `OP_SCOND`. The condition picks the first branch or
    /// the second one, which may be absent.
    pub(super) fn cond(&mut self) -> Outcome {
        let start = self.fr().ecode;
        // The way to the second branch, from the condition.
        let mut length = self.link(start + 1);
        if self.op_at(start + length) != OP_ALT {
            length -= 1 + LINK_SIZE;
        }
        let mut ecode = start + 1 + LINK_SIZE;
        self.fm().ecode = ecode;

        // An automatic or a written callout can stand before the condition.
        // The way to the second branch stays the same.
        if matches!(self.op_at(ecode), OP_CALLOUT | OP_CALLOUT_STR) {
            let (rc, callout_length) = self.do_callout();
            if rc > 0 {
                return Ok(Step::Return(MATCH_NOMATCH));
            }
            if rc < 0 {
                return Ok(Step::Return(rc));
            }
            ecode += callout_length;
            length -= callout_length;
            self.fm().ecode = ecode;
        }

        let current_recurse = self.fr().current_recurse;
        let condition = match self.op_at(ecode) {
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
                let locals = &mut self.fm().locals;
                locals.byte1 = u8::from(assertion == OP_ASSERT || assertion == OP_ASSERTBACK);
                locals.ptr = ecode;
                locals.size = length;
                return Ok(self.assertion_branch(ecode, RM5, GF_CONDASSERT));
            }
        };
        Ok(self.choose_branch(condition, length))
    }

    /// Goes on with the branch of a conditional group that the condition
    /// picks. A repeated group that may match an empty string starts a
    /// frame, so that its start is known at its closing.
    fn choose_branch(&mut self, condition: bool, length: usize) -> Step {
        let ecode = self.fr().ecode;
        let next = if condition {
            ecode + OP_LENGTHS[usize::from(self.op_at(ecode))]
        } else {
            ecode + length
        };
        self.fm().ecode = next;
        if self.fr().op == OP_SCOND {
            return Step::Recurse {
                ecode: next,
                rm: RM35,
                group: GF_NOCAPTURE,
            };
        }
        Step::Next
    }

    /// `RM5`, after a branch of an assertion that is a condition.
    pub(super) fn cond_resume(&mut self, rrc: i32) -> Outcome {
        let positive = self.fr().locals.byte1 != 0;
        let condition = match rrc {
            MATCH_ACCEPT => {
                self.take_accepted_captures()?;
                positive
            }
            MATCH_MATCH => positive,
            MATCH_NOMATCH | MATCH_THEN => {
                let branch = self.fr().locals.ptr;
                let next = branch + self.link(branch + 1);
                if self.op_at(next) == OP_ALT {
                    self.fm().locals.ptr = next;
                    return Ok(self.assertion_branch(next, RM5, GF_CONDASSERT));
                }
                !positive
            }
            MATCH_COMMIT | MATCH_SKIP | MATCH_PRUNE => !positive,
            _ => return Ok(Step::Return(rrc)),
        };
        // A true condition goes on after the assertion.
        if condition {
            let mut ecode = self.fr().ecode;
            loop {
                ecode += self.link(ecode + 1);
                if self.op_at(ecode) != OP_ALT {
                    break;
                }
            }
            self.fm().ecode = ecode;
        }
        let length = self.fr().locals.size;
        Ok(self.choose_branch(condition, length))
    }

    /// `RM35`, after a repeated conditional group. Its result goes back.
    pub(super) fn scond_resume(&mut self, rrc: i32) -> Step {
        Step::Return(rrc)
    }

    /// `OP_REVERSE` moves back by the fixed length of a branch of a
    /// lookbehind. In UTF mode the length counts characters.
    pub(super) fn reverse(&mut self) -> Step {
        let ecode = self.fr().ecode;
        let number = self.imm2(ecode + 1) as usize;
        let mut eptr = self.fr().eptr;
        if self.utf {
            for _ in 0..number {
                if eptr <= self.mb.check_subject {
                    self.fm().eptr = eptr;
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
        let frame = self.fm();
        frame.eptr = eptr;
        frame.ecode = ecode + 1 + IMM2_SIZE;
        Step::Next
    }

    /// `OP_VREVERSE` moves back by the greatest length of a branch of a
    /// lookbehind and tries the branch from there, then from each position
    /// forward up to the least length.
    pub(super) fn vreverse(&mut self) -> Step {
        let ecode = self.fr().ecode;
        let min = self.imm2(ecode + 1);
        let mut max = self.imm2(ecode + 1 + IMM2_SIZE);
        let mut eptr = self.fr().eptr;
        if self.utf {
            for i in 0..max {
                if eptr <= self.mb.check_subject {
                    if i < min {
                        self.fm().eptr = eptr;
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
        let frame = self.fm();
        frame.eptr = eptr;
        frame.locals.min = min;
        frame.locals.max = max;
        Step::Recurse {
            ecode: ecode + 1 + 2 * IMM2_SIZE,
            rm: RM37,
            group: 0,
        }
    }

    /// `RM37`, after a try of a branch of a lookbehind of varying length.
    pub(super) fn vreverse_resume(&mut self, rrc: i32) -> Step {
        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        let locals = &mut self.fm().locals;
        if locals.max <= locals.min {
            return Step::Return(MATCH_NOMATCH);
        }
        locals.max -= 1;
        let mut eptr = self.fr().eptr + 1;
        if self.utf {
            while eptr < self.mb.end_subject && self.subject[eptr] & 0xc0 == 0x80 {
                eptr += 1;
            }
        }
        self.fm().eptr = eptr;
        Step::Recurse {
            ecode: self.fr().ecode + 1 + 2 * IMM2_SIZE,
            rm: RM37,
            group: 0,
        }
    }
}
