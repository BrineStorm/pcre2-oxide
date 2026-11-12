//! The frame of one call of `internal_dfa_match()` of pcre2_dfa_match.c,
//! with the two lists of states that the call keeps in its workspace.

use super::INTS_PER_STATEBLOCK;
use crate::consts::*;
use crate::internal::NOTACHAR;

/// A result of a part of `internal_dfa_match()`. An error is a value
/// that the original returns from the middle of the function, which can
/// be an error code or the count of matches for `PCRE2_DFA_SHORTEST`.
pub(super) type Res<T> = Result<T, i32>;

/// A state, `stateblock` of the original: the offset of an opcode, a count
/// for repeats and a number of characters to skip.
#[derive(Clone, Copy)]
pub(super) struct State {
    pub offset: i32,
    pub count: i32,
    pub data: i32,
}

/// The arguments and the local variables of one call of
/// `internal_dfa_match()`.
pub(crate) struct Frame {
    pub(super) this_start_code: usize,
    pub(super) current_subject: usize,
    pub(super) start_offset: usize,
    /// The room of the vector of offsets, rounded down to pairs.
    pub(super) offsetcount: usize,
    /// The room of each of the two lists of states.
    pub(super) wscount: usize,
    pub(super) rlevel: u32,
    pub(super) end_code: usize,
    /// The indexes of the two lists of states in the workspace.
    pub(super) active_states: usize,
    pub(super) new_states: usize,
    pub(super) active_count: usize,
    pub(super) new_count: usize,
    pub(super) match_count: i32,
    pub(super) ptr: usize,
    /// The current character and its length, which is 0 at the end of
    /// the subject.
    pub(super) c: u32,
    pub(super) clen: usize,
    /// The state that the scan is at.
    pub(super) i: usize,
    pub(super) could_continue: bool,
    pub(super) reset_could_continue: bool,
    pub(super) partial_newline: bool,
}

impl Frame {
    pub(super) fn new(
        this_start_code: usize,
        current_subject: usize,
        start_offset: usize,
        offsetcount: usize,
        workspace_size: usize,
    ) -> Self {
        // Two integers are for bookkeeping. The rest is two lists of the
        // same size.
        let wscount = (workspace_size - 2) / (2 * INTS_PER_STATEBLOCK);
        Frame {
            this_start_code,
            current_subject,
            start_offset,
            offsetcount: offsetcount & !1,
            wscount,
            rlevel: 0,
            end_code: this_start_code,
            active_states: 2,
            new_states: 2 + wscount * INTS_PER_STATEBLOCK,
            active_count: 0,
            new_count: 0,
            match_count: PCRE2_ERROR_NOMATCH,
            ptr: current_subject,
            c: NOTACHAR,
            clen: 0,
            i: 0,
            could_continue: false,
            reset_could_continue: false,
            partial_newline: false,
        }
    }

    /// The state of the active list at an index.
    pub(super) fn active(&self, ws: &[i32], index: usize) -> State {
        let at = self.active_states + index * INTS_PER_STATEBLOCK;
        State {
            offset: ws[at],
            count: ws[at + 1],
            data: ws[at + 2],
        }
    }

    /// Adds a state for the current character, `ADD_ACTIVE`.
    pub(super) fn add_active(&mut self, ws: &mut [i32], offset: i32, count: i32) -> Res<()> {
        if self.active_count >= self.wscount {
            return Err(PCRE2_ERROR_DFA_WSSIZE);
        }
        let at = self.active_states + self.active_count * INTS_PER_STATEBLOCK;
        ws[at] = offset;
        ws[at + 1] = count;
        self.active_count += 1;
        Ok(())
    }

    /// Adds a state for the next character, `ADD_NEW`.
    pub(super) fn add_new(&mut self, ws: &mut [i32], offset: i32, count: i32) -> Res<()> {
        if self.new_count >= self.wscount {
            return Err(PCRE2_ERROR_DFA_WSSIZE);
        }
        let at = self.new_states + self.new_count * INTS_PER_STATEBLOCK;
        ws[at] = offset;
        ws[at + 1] = count;
        self.new_count += 1;
        Ok(())
    }

    /// Adds a state for the next character with a number of characters
    /// to skip, `ADD_NEW_DATA`.
    pub(super) fn add_new_data(
        &mut self,
        ws: &mut [i32],
        offset: i32,
        count: i32,
        data: i32,
    ) -> Res<()> {
        let at = self.new_states + self.new_count * INTS_PER_STATEBLOCK;
        self.add_new(ws, offset, count)?;
        ws[at + 2] = data;
        Ok(())
    }

    /// Takes back the state that was added last for the current
    /// character. A possessive repeat does it with the state that stands
    /// for no further match of its item.
    pub(super) fn drop_active(&mut self) {
        self.active_count = self.active_count.saturating_sub(1);
    }
}
