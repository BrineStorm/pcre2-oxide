//! Callouts during a match. After `do_callout()` and the case
//! `OP_CALLOUT` of `match()` in pcre2_match.c, and `pcre2_callout_block`
//! of pcre2.h.

use crate::code_unit::CodeUnit;
use std::sync::Arc;

use super::engine::*;
use crate::consts::*;
use crate::internal::*;

/// What a callout function gets, `pcre2_callout_block` of the original.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub struct CalloutBlock<'a, U: CodeUnit = u8> {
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
    pub mark: Option<&'a [U]>,
    /// The subject of the match.
    pub subject: &'a [U],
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
    pub callout_string: Option<&'a [U]>,
    /// The delimiter that the string starts with in the pattern. The
    /// original finds it in the byte before the string.
    pub callout_string_delimiter: u8,
    /// The code of the pattern, which the mark and the string are parts
    /// of. The C interface hands out pointers that reach the code units
    /// around them, as the original does.
    #[doc(hidden)]
    pub pattern_code: &'a [U],
    /// `PCRE2_CALLOUT_STARTMATCH` for the first callout of a try at a new
    /// position, `PCRE2_CALLOUT_BACKTRACK` after a backtrack.
    pub callout_flags: u32,
}

/// A callout function. A positive result fails the match at this point, a
/// negative one ends the match with it as an error.
pub type Callout<U = u8> = Arc<CalloutFn<U>>;

/// The function behind a `Callout`.
pub type CalloutFn<U = u8> = dyn Fn(&CalloutBlock<U>) -> i32 + Send + Sync;

impl<U: CodeUnit> Matcher<'_, U> {
    /// Calls the callout function for the callout at the code position,
    /// `do_callout()`. Gives its result, or 0 without a function, and the
    /// length of the callout item.
    pub(super) fn do_callout(&mut self) -> (i32, usize) {
        let ecode = self.fr().ecode();
        let numbered = self.op(ecode) == OP_CALLOUT;
        let length = if numbered {
            U::OP_LENGTHS[usize::from(OP_CALLOUT)]
        } else {
            // A length of zero, which only damaged code has, would keep
            // the match at this item.
            self.link(ecode + 1 + 2 * U::LINK_SIZE).max(1)
        };
        let Some(callout) = self.callout else {
            return (0, length);
        };

        // The offsets start with an unset pair for the whole match, as the
        // original passes its vector of offsets from two places before the
        // vector of the frame.
        let mut offsets = std::mem::take(&mut self.callout_offsets);
        offsets.clear();
        offsets.extend_from_slice(&[PCRE2_UNSET; 2]);
        offsets.extend_from_slice(self.offsets());
        let frame = self.fr();
        let (offset_top, capture_last, eptr) =
            (frame.offset_top(), frame.capture_last(), frame.eptr());
        let mark = self
            .mb
            .nomatch_mark
            .map(|at| self.units(at, crate::reader::unit(self.code, at - 1) as usize));
        let (callout_number, string_offset, string, delimiter) = if numbered {
            (u32::from(self.op(ecode + 1 + 2 * U::LINK_SIZE)), 0, None, 0)
        } else {
            let start = ecode + 1 + 4 * U::LINK_SIZE;
            let string_length = length.saturating_sub(1 + 4 * U::LINK_SIZE + 2);
            (
                0,
                self.link(ecode + 1 + 3 * U::LINK_SIZE),
                Some(self.units(start + 1, string_length)),
                self.op(start),
            )
        };
        let block = CalloutBlock {
            version: 2,
            callout_number,
            capture_top: (offset_top / 2 + 1) as u32,
            capture_last,
            offset_vector: &offsets,
            mark,
            subject: &self.subject[..self.callout_subject_length],
            start_match: self.callout_start_match,
            current_position: eptr,
            pattern_position: self.link(ecode + 1),
            next_item_length: self.link(ecode + 1 + U::LINK_SIZE),
            callout_string_offset: string_offset,
            callout_string: string,
            callout_string_delimiter: delimiter,
            pattern_code: self.code,
            callout_flags: self.mb.callout_flags,
        };
        let rc = callout(&block);
        self.mb.callout_flags = 0;
        self.callout_offsets = offsets;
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
        self.fm().add_ecode(length);
        Step::Next
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::compile::compile;
    use crate::context::MatchContext;
    use crate::match_data::MatchData;
    use crate::r#match::match_pattern;
    use std::sync::Mutex;

    #[test]
    fn a_callout_sees_the_captures_so_far_and_why_it_runs() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let record = Arc::clone(&seen);
        let callout: Callout = Arc::new(move |block: &CalloutBlock| {
            record.lock().unwrap().push((
                block.callout_number,
                block.offset_vector.to_vec(),
                block.capture_top,
                block.callout_flags,
            ));
            0
        });
        let mut context = MatchContext::new();
        context.set_callout(Some(callout));
        let code = compile(b"(a)(?C1)b|(a)(?C2)c", 0, None).unwrap();
        let mut data = MatchData::from_pattern(&code);
        assert_eq!(
            match_pattern(&code, b"ac", 0, 0, &mut data, Some(&context)),
            3
        );

        // The pair of the whole match is unset. The second callout comes
        // after a backtrack and no longer starts the try.
        let unset = PCRE2_UNSET;
        assert_eq!(
            *seen.lock().unwrap(),
            [
                (
                    1,
                    vec![unset, unset, 0, 1, unset, unset],
                    2,
                    PCRE2_CALLOUT_STARTMATCH
                ),
                (
                    2,
                    vec![unset, unset, unset, unset, 0, 1],
                    3,
                    PCRE2_CALLOUT_BACKTRACK
                ),
            ]
        );
    }
}
