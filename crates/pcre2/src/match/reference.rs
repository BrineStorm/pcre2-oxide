//! Back references, possibly repeated. After `match_ref()` and the cases
//! `OP_DNREF` to `OP_REFI` of `match()` in pcre2_match.c.

use super::engine::*;
use super::repeat_char::{REPTYPE_MIN, REPTYPE_POS, REP_MAX, REP_MIN, REP_TYP};
use crate::code_unit::get_char_inc;
use crate::code_unit::CodeUnit;
use crate::consts::*;
use crate::internal::*;

/// The flags of a caseless reference, `REFI_FLAG_CASELESS_RESTRICT` and
/// `REFI_FLAG_TURKISH_CASING`.
const REFI_FLAG_CASELESS_RESTRICT: u8 = 0x1;
const REFI_FLAG_TURKISH_CASING: u8 = 0x2;

/// What a back reference finds at the subject position.
enum Reference {
    /// The reference matches this many code units.
    Match(usize),
    NoMatch,
    /// The subject ends inside the reference.
    Partial,
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Tells whether two characters are the same without case in UTF or
    /// UCP mode, with the sets of characters that have more than two cases.
    fn same_without_case(c: u32, d: u32, caseopts: u8) -> bool {
        let restrict = caseopts & REFI_FLAG_CASELESS_RESTRICT != 0;
        if !restrict && caseopts & REFI_FLAG_TURKISH_CASING != 0 && ucd_any_i(d) {
            return ucd_fold_i_turkish(c) == ucd_fold_i_turkish(d);
        }
        if c == d || c == ucd_othercase(d) {
            return true;
        }
        let set = &UCD_CASELESS_SETS[usize::from(ucd_caseset(d))..];
        // A restricted match ignores the sets that start with ASCII.
        if restrict && set[0] < 128 {
            return false;
        }
        for &member in set {
            if c < member {
                return false;
            }
            if c == member {
                return true;
            }
        }
        false
    }

    /// Matches the string of a capture group at the subject position,
    /// `match_ref()`. `offset` is the index of the group in the vector of
    /// offsets. An unset group matches nothing, or an empty string with
    /// `PCRE2_MATCH_UNSET_BACKREF`.
    fn match_ref(&self, st: &Stack<'_>, offset: usize, caseless: bool, caseopts: u8) -> Reference {
        let ovector = st.offsets();
        if offset >= st.fr().offset_top() || ovector[offset].whole() == PCRE2_UNSET {
            return if self.mb.poptions & PCRE2_MATCH_UNSET_BACKREF != 0 {
                Reference::Match(0)
            } else {
                Reference::NoMatch
            };
        }
        let start = st.fr().eptr();
        let mut eptr = start;
        let mut p = ovector[offset].whole();
        let end_ref = ovector[offset + 1].whole();
        let end = self.mb.end_subject;
        // After \C in UTF mode a repeat can back off to before its start,
        // and a group can end before it starts. Its length wraps in the
        // original. A caseless match in UTF or UCP mode then compares
        // nothing, and a match unit by unit has no end. Where the original
        // reads past the subject, the reference matches nothing here.
        let inverted = end_ref < p;

        if caseless {
            if self.utf || self.mb.poptions & PCRE2_UCP != 0 {
                // A character and its other case may have different lengths
                // in UTF-8, so the length counts along the reference.
                while p < end_ref {
                    if eptr >= end {
                        return Reference::Partial;
                    }
                    let c = get_char_inc(self.subject, &mut eptr, self.utf);
                    let d = get_char_inc(self.subject, &mut p, self.utf);
                    if !Self::same_without_case(c, d, caseopts) {
                        return Reference::NoMatch;
                    }
                }
            } else {
                while inverted || p < end_ref {
                    if eptr >= end {
                        return Reference::Partial;
                    }
                    if p >= end {
                        return Reference::NoMatch;
                    }
                    if self.lcc(self.subject[p].to_u32()) != self.lcc(self.subject[eptr].to_u32()) {
                        return Reference::NoMatch;
                    }
                    p += 1;
                    eptr += 1;
                }
            }
        } else if self.mb.partial != 0 {
            while inverted || p < end_ref {
                if eptr >= end {
                    return Reference::Partial;
                }
                if p >= end {
                    return Reference::NoMatch;
                }
                if self.subject[p] != self.subject[eptr] {
                    return Reference::NoMatch;
                }
                p += 1;
                eptr += 1;
            }
        } else {
            if inverted {
                return Reference::NoMatch;
            }
            let length = end_ref - p;
            if end - eptr < length || self.subject[p..end_ref] != self.subject[eptr..eptr + length]
            {
                return Reference::NoMatch;
            }
            eptr += length;
        }
        Reference::Match(eptr - start)
    }

    /// `match_ref()` for the reference of the current frame, which has its
    /// group, caseless flag and case options.
    fn frame_ref(&self, st: &Stack<'_>) -> Reference {
        let frame = st.fr();
        let (caseless, caseopts) = (frame.byte1() != 0, frame.byte2());
        self.match_ref(st, frame.ref_repeat().offset(), caseless, caseopts)
    }

    /// One more match of the reference of the current frame. Gives the
    /// outcome of a failure, after the check for a partial match.
    fn ref_step(&mut self, st: &mut Stack<'_>) -> Option<StepResult> {
        match self.frame_ref(st) {
            Reference::Match(length) => {
                st.fm().add_eptr(length);
                None
            }
            found => {
                if matches!(found, Reference::Partial) {
                    let end = self.mb.end_subject;
                    st.fm().set_eptr(end);
                }
                Some(self.check_partial(st).map(|()| Step::Return(MATCH_NOMATCH)))
            }
        }
    }

    /// `OP_REF`, `OP_REFI`, `OP_DNREF` and `OP_DNREFI`, with the repeat that
    /// may follow. A reference by a duplicated name uses the first of its
    /// groups that is set, or the last one.
    pub(super) fn reference(&mut self, st: &mut Stack<'_>, op: u8) -> StepResult {
        let mut ecode = st.fr().ecode();
        let caseless = op == OP_REFI || op == OP_DNREFI;
        let offset;
        let caseopts;
        if op == OP_DNREF || op == OP_DNREFI {
            caseopts = if caseless {
                self.op(ecode + 1 + 2 * U::IMM2_SIZE)
            } else {
                0
            };
            let first = self.imm2(ecode + 1) as usize;
            let count = self.imm2(ecode + 1 + U::IMM2_SIZE) as usize;
            ecode += 1 + 2 * U::IMM2_SIZE + usize::from(caseless);
            let mut found = 0;
            for number in NameTable::of(*self.re).numbers(first, count) {
                found = (2 * number as usize).wrapping_sub(2);
                if found < st.fr().offset_top() && st.offset(found) != PCRE2_UNSET {
                    break;
                }
            }
            offset = found;
        } else {
            caseopts = if caseless {
                self.op(ecode + 1 + U::IMM2_SIZE)
            } else {
                0
            };
            offset = (2 * self.imm2(ecode + 1) as usize).wrapping_sub(2);
            ecode += 1 + U::IMM2_SIZE + usize::from(caseless);
        }
        let mut frame = st.fm();
        frame.set_byte1(u8::from(caseless));
        frame.set_byte2(caseopts);
        frame.ref_repeat().set_offset(offset);

        let repeat = self.op(ecode);
        let (min, max, reptype) = match repeat {
            OP_CRRANGE | OP_CRMINRANGE | OP_CRPOSRANGE => {
                let min = self.imm2(ecode + 1);
                let max = match self.imm2(ecode + 1 + U::IMM2_SIZE) {
                    0 => u32::MAX,
                    max => max,
                };
                ecode += 1 + 2 * U::IMM2_SIZE;
                (min, max, REP_TYP[usize::from(repeat - OP_CRSTAR)])
            }
            OP_CRSTAR..=OP_CRPOSQUERY => {
                ecode += 1;
                let kind = usize::from(repeat - OP_CRSTAR);
                (REP_MIN[kind], REP_MAX[kind], REP_TYP[kind])
            }
            _ => {
                // A single reference.
                st.fm().set_ecode(ecode);
                if let Some(outcome) = self.ref_step(st) {
                    return outcome;
                }
                return Ok(Step::Next);
            }
        };
        let mut frame = st.fm();
        frame.set_ecode(ecode);
        let mut repeat = frame.ref_repeat();
        repeat.set_min(min);
        repeat.set_max(max);

        // An empty group matches however many times. So does an unset one
        // that may be repeated zero times or that matches as empty.
        let ovector = st.offsets();
        if offset < st.fr().offset_top() && ovector[offset].whole() != PCRE2_UNSET {
            if ovector[offset].whole() == ovector[offset + 1].whole() {
                return Ok(Step::Next);
            }
        } else if min == 0 || self.mb.poptions & PCRE2_MATCH_UNSET_BACKREF != 0 {
            return Ok(Step::Next);
        }

        for _ in 0..min {
            if let Some(outcome) = self.ref_step(st) {
                return outcome;
            }
        }
        if min == max {
            return Ok(Step::Next);
        }
        if reptype == REPTYPE_MIN {
            return Ok(self.try_rest(st, RM20));
        }

        // A maximizing repeat takes as many as it can. When a caseless
        // match had other lengths than the group, it counts again for each
        // try. The group is set here, or the least count failed above. The
        // length wraps for a group that ends before it starts, as in the
        // original.
        let ovector = st.offsets();
        let length = ovector[offset + 1]
            .whole()
            .wrapping_sub(ovector[offset].whole());
        let start = st.fr().eptr();
        let mut repeat = st.fm().ref_repeat();
        repeat.set_start(start);
        repeat.set_length(length);
        let mut samelengths = true;
        let mut count = min;
        while count < max {
            match self.frame_ref(st) {
                Reference::Match(slength) => {
                    if slength != length {
                        samelengths = false;
                    }
                    if slength == 0 {
                        // Only a group that ends before it starts matches
                        // as empty here. It does so every time, so the
                        // original counts on to the greatest count.
                        count = max;
                        break;
                    }
                    st.fm().add_eptr(slength);
                }
                found => {
                    // The position stays for a soft partial match.
                    if matches!(found, Reference::Partial)
                        && self.mb.partial != 0
                        && self.mb.end_subject > self.mb.start_used_ptr
                    {
                        self.hit_end()?;
                    }
                    break;
                }
            }
            count += 1;
        }
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        if samelengths {
            return Ok(self.try_rest(st, RM21));
        }
        st.fm().ref_repeat().set_max(count);
        Ok(self.try_rest(st, RM22))
    }

    /// `RM20`, after a try of a minimizing repeat of a reference.
    pub(super) fn ref_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> StepResult {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !st.fm().ref_repeat().count_up() {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        if let Some(outcome) = self.ref_step(st) {
            return outcome;
        }
        Ok(self.try_rest(st, RM20))
    }

    /// `RM21`, after a try of a maximizing repeat whose matches all had the
    /// length of the group. The position goes back by one match.
    pub(super) fn ref_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> StepResult {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        let repeat = st.fr().ref_repeat();
        let (start, length) = (repeat.start(), repeat.length());
        let eptr = st.fr().eptr();
        if length <= eptr - start {
            st.fm().set_eptr(eptr - length);
        } else if length <= isize::MAX as usize {
            return Ok(Step::Return(MATCH_NOMATCH));
        } else {
            // The wrapped length of a group that ends before it starts moves
            // the position forward, past the end of the subject in the end.
            // The original then tries the rest at each position until the
            // count of frames reaches its limit. Past the end it reads
            // outside the subject, so here the limit is reached at once.
            let next = eptr + length.wrapping_neg();
            if next > self.mb.end_subject {
                return Err(PCRE2_ERROR_MATCHLIMIT);
            }
            st.fm().set_eptr(next);
        }
        Ok(self.try_rest(st, RM21))
    }

    /// `RM22`, after a try of a maximizing repeat whose matches had other
    /// lengths. The repeat is matched again with one match less.
    pub(super) fn ref_lengths_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Step {
        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        let repeat = st.fr().ref_repeat();
        let (start, min, max) = (repeat.start(), repeat.min(), repeat.max());
        if st.fr().eptr() == start {
            return Step::Return(MATCH_NOMATCH);
        }
        let mut frame = st.fm();
        frame.set_eptr(start);
        frame.ref_repeat().set_max(max - 1);
        for _ in min..max - 1 {
            if let Reference::Match(slength) = self.frame_ref(st) {
                st.fm().add_eptr(slength);
            }
        }
        self.try_rest(st, RM22)
    }
}
