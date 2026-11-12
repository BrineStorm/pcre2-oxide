//! Callouts during a match. After `do_callout()` and the case
//! `OP_CALLOUT` of `match()` in pcre2_match.c, and `pcre2_callout_block`
//! of pcre2.h.

use std::sync::Arc;

use super::engine::*;
use crate::config::LINK_SIZE;
use crate::consts::*;
use crate::internal::*;

/// What a callout function gets, `pcre2_callout_block` of the original.
#[derive(Debug, Clone, Copy)]
pub struct CalloutBlock<'a> {
    /// The version of the block, which is 2.
    pub version: u32,
    /// The number of a numbered callout, 255 for an automatic one, 0 for
    /// one with a string.
    pub callout_number: u32,
    /// One more than the highest group that is set.
    pub capture_top: u32,
    /// The most recent group that was set.
    pub capture_last: u32,
    /// The offsets of the groups, two for each, from group 0. The pair of
    /// group 0 is unset, as the match is not complete.
    pub offset_vector: &'a [usize],
    /// The most recent mark, if any.
    pub mark: Option<&'a [u8]>,
    /// The subject of the match.
    pub subject: &'a [u8],
    /// The offset at which this try of the match started.
    pub start_match: usize,
    /// The current position in the subject.
    pub current_position: usize,
    /// The offset of the next item in the pattern.
    pub pattern_position: usize,
    /// The length of the next item in the pattern.
    pub next_item_length: usize,
    /// The offset of the string of a callout with a string in the pattern.
    pub callout_string_offset: usize,
    /// The string of a callout with a string.
    pub callout_string: Option<&'a [u8]>,
    /// The delimiter that the string starts with in the pattern. The
    /// original finds it in the byte before the string.
    pub callout_string_delimiter: u8,
    /// `PCRE2_CALLOUT_STARTMATCH` for the first callout of a try at a new
    /// position, `PCRE2_CALLOUT_BACKTRACK` after a backtrack.
    pub callout_flags: u32,
}

/// A callout function. A positive result fails the match at this point, a
/// negative one ends the match with it as an error.
pub type Callout = Arc<dyn Fn(&CalloutBlock) -> i32 + Send + Sync>;

impl Matcher<'_> {
    /// Calls the callout function for the callout at the code position,
    /// `do_callout()`. Gives its result, or 0 without a function, and the
    /// length of the callout item.
    pub(super) fn do_callout(&mut self) -> (i32, usize) {
        let ecode = self.fr().ecode;
        let numbered = self.op_at(ecode) == OP_CALLOUT;
        let length = if numbered {
            OP_LENGTHS[usize::from(OP_CALLOUT)]
        } else {
            self.link(ecode + 1 + 2 * LINK_SIZE)
        };
        let Some(callout) = self.callout else {
            return (0, length);
        };

        // The offsets start with an unset pair for the whole match, as the
        // original passes its vector of offsets from two places before the
        // vector of the frame.
        let mut offsets = vec![PCRE2_UNSET; 2 + self.ovec_len];
        offsets[2..].copy_from_slice(&self.ovectors[self.ovec(self.f)]);
        let frame = *self.fr();
        let mark = self.mb.nomatch_mark.map(|at| {
            let length = usize::from(self.code[at - 1]);
            &self.code[at..at + length]
        });
        let (callout_number, string_offset, string, delimiter) = if numbered {
            (u32::from(self.op_at(ecode + 1 + 2 * LINK_SIZE)), 0, None, 0)
        } else {
            let start = ecode + 1 + 4 * LINK_SIZE;
            let string_length = length - (1 + 4 * LINK_SIZE) - 2;
            (
                0,
                self.link(ecode + 1 + 3 * LINK_SIZE),
                Some(&self.code[start + 1..start + 1 + string_length]),
                self.op_at(start),
            )
        };
        let block = CalloutBlock {
            version: 2,
            callout_number,
            capture_top: (frame.offset_top / 2 + 1) as u32,
            capture_last: frame.capture_last,
            offset_vector: &offsets,
            mark,
            subject: &self.subject[..self.callout_subject_length],
            start_match: self.callout_start_match,
            current_position: frame.eptr,
            pattern_position: self.link(ecode + 1),
            next_item_length: self.link(ecode + 1 + LINK_SIZE),
            callout_string_offset: string_offset,
            callout_string: string,
            callout_string_delimiter: delimiter,
            callout_flags: self.mb.callout_flags,
        };
        let rc = callout(&block);
        self.mb.callout_flags = 0;
        (rc, length)
    }

    /// `OP_CALLOUT` and `OP_CALLOUT_STR`. A positive result backtracks, a
    /// negative one passes back as an error.
    pub(super) fn callout_op(&mut self) -> Step {
        let (rc, length) = self.do_callout();
        if rc > 0 {
            return Step::Return(MATCH_NOMATCH);
        }
        if rc < 0 {
            return Step::Return(rc);
        }
        self.fm().ecode += length;
        Step::Next
    }
}
