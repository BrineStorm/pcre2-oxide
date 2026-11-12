//! Calls of groups and of the whole pattern. After `recurse_update_offsets()`
//! and the case of `match()` in pcre2_match.c for `OP_RECURSE`, with the
//! ways out of a call at (*ACCEPT) and at the closing of the called group.
//!
//! A call runs the branches of its group in frames of the kind
//! `GF_RECURSE`. The frame before the first of them stays at `OP_RECURSE`
//! and keeps the captures from before the call, which the end of the call
//! puts back.

use super::engine::*;
use crate::config::LINK_SIZE;
use crate::consts::*;
use crate::internal::*;

impl Matcher<'_> {
    /// `OP_RECURSE`. The called group is found by its offset in the code,
    /// which works for groups with the same number. The whole pattern has
    /// the number zero.
    pub(super) fn recursion(&mut self) -> Outcome {
        let frame = *self.fr();
        let bracode = self.link(frame.ecode + 1);
        let number = if bracode == 0 {
            0
        } else {
            self.imm2(bracode + 1 + LINK_SIZE)
        };

        // A call of the group that is already running, at the same position
        // and with no further character looked at, would never end. Some of
        // these loops are caught when the pattern is compiled. Without the
        // check the limits of the match stop them.
        if frame.current_recurse != RECURSE_UNSET {
            let mut offset = frame.last_group_offset;
            while offset != PCRE2_UNSET {
                let p = Self::group_start(offset)?;
                if self.frames[offset].group_frame_type == GF_RECURSE | number {
                    if frame.eptr == self.frames[p].eptr
                        && self.mb.last_used_ptr == self.frames[p].recurse_last_used
                        && self.mb.moptions & PCRE2_DISABLE_RECURSELOOP_CHECK == 0
                    {
                        return Err(PCRE2_ERROR_RECURSELOOP);
                    }
                    break;
                }
                offset = self.frames[p].last_group_offset;
            }
        }

        let last_used = self.mb.last_used_ptr;
        let current = self.fm();
        current.recurse_last_used = last_used;
        current.locals.ptr = bracode;
        current.locals.frame_type = GF_RECURSE | number;
        Ok(Step::Recurse {
            ecode: bracode + OP_LENGTHS[usize::from(self.op_at(bracode))],
            rm: RM11,
            group: GF_RECURSE | number,
        })
    }

    /// `RM11`, after a branch of a called group. A backtracking verb does
    /// not act beyond the call in which it stands, where it fails the whole
    /// call. A verb from after the end of the call is passed back.
    pub(super) fn recursion_resume(&mut self, mut rrc: i32) -> Step {
        let start_branch = self.fr().locals.ptr;
        let frame_type = self.fr().locals.frame_type;
        let next = start_branch + self.link(start_branch + 1);

        if (MATCH_COMMIT..=MATCH_THEN).contains(&rrc)
            && self.mb.verb_current_recurse == frame_type ^ GF_RECURSE
        {
            if rrc == MATCH_THEN
                && self.mb.verb_ecode_ptr < next
                && (self.op_at(start_branch) == OP_ALT || self.op_at(next) == OP_ALT)
            {
                rrc = MATCH_NOMATCH;
            } else {
                return Step::Return(MATCH_NOMATCH);
            }
        }

        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        self.fm().locals.ptr = next;
        if self.op_at(next) != OP_ALT {
            return Step::Return(MATCH_NOMATCH);
        }
        Step::Recurse {
            ecode: next + OP_LENGTHS[usize::from(OP_ALT)],
            rm: RM11,
            group: frame_type,
        }
    }

    /// `OP_ACCEPT` in a call ends the innermost call. The match goes on
    /// after `OP_RECURSE` in the frame of the call, with the position, the
    /// mark and the start of the match, which `\K` may have moved, from
    /// this frame. This is the one place where the frame changes without a
    /// return.
    pub(super) fn accept_in_recursion(&mut self) -> Outcome {
        let frame = *self.fr();
        let mut offset = frame.last_group_offset;
        let p = loop {
            let p = Self::group_start(offset)?;
            if self.frames[offset].group_frame_type & GF_IDMASK == GF_RECURSE {
                break p;
            }
            offset = self.frames[p].last_group_offset;
        };
        let previous = &mut self.frames[p];
        previous.eptr = frame.eptr;
        previous.mark = frame.mark;
        previous.start_match = frame.start_match;
        previous.ecode += 1 + LINK_SIZE;
        self.f = p;
        Ok(Step::Next)
    }

    /// The end of a call at the closing of its group, `OP_KET` of the
    /// original. `p` is the frame at `OP_RECURSE`. The match goes on after
    /// the call in the current frame with the captures from before the
    /// call. Groups that the call lists keep what the call captured.
    pub(super) fn recursion_end(&mut self, p: usize) {
        let previous = self.frames[p];
        let after = previous.ecode + 1 + LINK_SIZE;
        self.fm().ecode = after;
        if self.op_at(after) == OP_CREF {
            self.recurse_update_offsets(p);
        } else {
            let offset_top = self.fr().offset_top;
            self.copy_offsets(p, 0, offset_top);
            self.fm().offset_top = previous.offset_top;
        }
        let frame = self.fm();
        frame.capture_last = previous.capture_last;
        frame.current_recurse = previous.current_recurse;
    }

    /// Copies `count` offsets from `at` on from the vector of the frame `p`
    /// into the vector of the current frame, as far as the vectors reach.
    fn copy_offsets(&mut self, p: usize, at: usize, count: usize) {
        let end = (at + count).min(self.ovec_len);
        if at < end {
            let from = self.ovec(p).start;
            let to = self.ovec(self.f).start;
            self.ovectors.copy_within(from + at..from + end, to + at);
        }
    }

    /// Puts the captures from before a call back, except for the groups in
    /// the list after `OP_RECURSE`, and moves the code position after the
    /// list. `recurse_update_offsets()` of the original. The list is a row
    /// of `OP_CREF` with group numbers that go up. Offsets count from 2
    /// here as in the original, where the pair of the whole match comes
    /// first, so the vector of a frame starts at offset 2.
    fn recurse_update_offsets(&mut self, p: usize) {
        let offset_top = self.fr().offset_top + 2;
        let mut ecode = self.fr().ecode;
        let mut offset = 2;

        loop {
            let group = 2 * self.imm2(ecode + 1) as usize;
            ecode += 1 + IMM2_SIZE;

            // A group after the highest capture of the call is not set, and
            // neither are the groups after it in the list.
            if group >= offset_top || group < offset {
                while self.op_at(ecode) == OP_CREF {
                    ecode += 1 + IMM2_SIZE;
                }
                break;
            }
            self.copy_offsets(p, offset - 2, group - offset);
            offset = group + 2;
            if self.op_at(ecode) != OP_CREF {
                break;
            }
        }

        self.copy_offsets(p, offset - 2, offset_top.saturating_sub(offset));
        let previous_top = self.frames[p].offset_top;
        let frame = self.fm();
        frame.ecode = ecode;
        frame.offset_top = if offset <= previous_top {
            previous_top
        } else {
            offset - 2
        };
    }
}
