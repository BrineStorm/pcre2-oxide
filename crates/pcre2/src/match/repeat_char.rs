//! Repeats of one character and of a character that must not match. After
//! the cases of `match()` in pcre2_match.c from `OP_EXACT` to
//! `OP_MINQUERYI` and from `OP_NOTEXACT` to `OP_NOTMINQUERYI`.
//!
//! A minimizing repeat tries the rest of the pattern before each further
//! character. A maximizing one takes as many characters as it can and
//! backs off one at a time. The last try of a maximizing repeat goes on in
//! its own frame, as in the original, so the count of frames is the same.

use super::engine::*;
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, get_char_inc, get_char_len, ord2utf};
use crate::internal::*;

/// The kinds of repeats, `REPTYPE_MIN`, `REPTYPE_MAX` and `REPTYPE_POS`.
pub(crate) const REPTYPE_MIN: u8 = 0;
pub(crate) const REPTYPE_MAX: u8 = 1;
pub(crate) const REPTYPE_POS: u8 = 2;

const UNLIMITED: u32 = u32::MAX;

/// The counts and kinds of the repeats from `OP_CRSTAR` to `OP_CRPOSRANGE`,
/// `rep_min`, `rep_max` and `rep_typ` of the original. The ranges have
/// their counts in the code.
pub(crate) const REP_MIN: [u32; 12] = [0, 0, 1, 1, 0, 0, 0, 0, 0, 1, 0, 0];
pub(crate) const REP_MAX: [u32; 12] = [
    UNLIMITED, UNLIMITED, UNLIMITED, UNLIMITED, 1, 1, 0, 0, UNLIMITED, UNLIMITED, 1, 0,
];
pub(crate) const REP_TYP: [u8; 12] = [
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_MAX,
    REPTYPE_MIN,
    REPTYPE_POS,
    REPTYPE_POS,
    REPTYPE_POS,
    REPTYPE_POS,
];

impl<U: CodeUnit, D: Frames + Results<U>> Core<'_, U, D> {
    /// The least and the greatest count and the kind of a repeat of one
    /// character, with the code position after the opcode and its count.
    /// `first` is the first opcode of its family. All families of single
    /// character repeats have the order of `OP_STAR` to `OP_POSUPTO`.
    pub(super) fn single_repeat(&self, st: &Stack<'_>, op: u8, first: u8) -> (u32, u32, u8, usize) {
        let ecode = st.fr().ecode();
        let count = self.imm2(ecode + 1);
        let after_count = ecode + 1 + U::IMM2_SIZE;
        match op - first {
            // From * to ??, like the class repeats.
            kind @ 0..=5 => {
                let kind = usize::from(kind);
                (REP_MIN[kind], REP_MAX[kind], REP_TYP[kind], ecode + 1)
            }
            6 => (0, count, REPTYPE_MAX, after_count),
            7 => (0, count, REPTYPE_MIN, after_count),
            8 => (count, count, REPTYPE_MAX, after_count),
            9 => (0, UNLIMITED, REPTYPE_POS, ecode + 1),
            10 => (1, UNLIMITED, REPTYPE_POS, ecode + 1),
            11 => (0, 1, REPTYPE_POS, ecode + 1),
            _ => (0, count, REPTYPE_POS, after_count),
        }
    }

    /// `RMATCH` from the current code position.
    pub(super) fn try_rest(&self, st: &Stack<'_>, rm: u8) -> Step {
        self.rmatch(st.fr().ecode(), rm, 0)
    }

    /// The repeats of one character, `OP_STAR` to `OP_POSUPTOI`.
    pub(super) fn char_repeat(&mut self, st: &mut Stack<'_>, op: u8) -> StepResult {
        let caseless = op >= OP_STARI;
        let first = if caseless { OP_STARI } else { OP_STAR };
        let (min, max, reptype, ecode) = self.single_repeat(st, op, first);
        let mut repeat = st.fm().char_repeat();
        repeat.set_min(min);
        repeat.set_max(max);

        if self.utf {
            let (fc, length) = get_char_len(self.code, ecode, true);
            let mut frame = st.fm();
            frame.set_byte1(length as u8);
            frame.set_ecode(ecode + length);
            frame.char_repeat().set_charptr(ecode);
            if length > 1 {
                return self.wide_char_repeat(st, fc, caseless, reptype);
            }
            st.fm().char_repeat().set_c(fc);
        } else {
            let c = crate::reader::unit(self.code, ecode);
            let mut frame = st.fm();
            frame.set_ecode(ecode + 1);
            frame.char_repeat().set_c(c);
        }
        if caseless {
            self.caseless_char_repeat(st, reptype)
        } else {
            self.caseful_char_repeat(st, reptype)
        }
    }

    /// Matches a character of several code units, or its other case, at the
    /// subject position and moves past it.
    fn wide_char_step(&mut self, st: &mut Stack<'_>) -> bool {
        let frame = st.fr();
        let eptr = frame.eptr();
        let (length, oclength) = (usize::from(frame.byte1()), usize::from(frame.byte2()));
        let repeat = frame.char_repeat();
        let (charptr, oc) = (repeat.charptr(), repeat.oc());
        let end = self.mb.end_subject;
        if eptr + length <= end && self.subject[eptr..eptr + length] == *self.units(charptr, length)
        {
            st.fm().add_eptr(length);
            return true;
        }
        // The other case is kept as a character and written out here.
        let mut other = [U::default(); 6];
        if oclength > 0 {
            ord2utf(oc, &mut other);
        }
        if oclength > 0
            && eptr + oclength <= end
            && self.subject[eptr..eptr + oclength] == other[..oclength]
        {
            st.fm().add_eptr(oclength);
            return true;
        }
        false
    }

    /// A repeat of a character of several code units in UTF mode. Its other
    /// case may have another length.
    fn wide_char_repeat(
        &mut self,
        st: &mut Stack<'_>,
        fc: u32,
        caseless: bool,
        reptype: u8,
    ) -> StepResult {
        let othercase = ucd_othercase(fc);
        let mut buffer = [U::default(); 6];
        let oclength = if caseless && othercase != fc {
            ord2utf(othercase, &mut buffer)
        } else {
            0
        };
        let mut frame = st.fm();
        frame.set_byte2(oclength as u8);
        let mut repeat = frame.char_repeat();
        repeat.set_oc(othercase);
        let (min, max) = (repeat.min(), repeat.max());

        for _ in 0..min {
            if !self.wide_char_step(st) {
                self.check_partial(st)?;
                return Ok(Step::Return(MATCH_NOMATCH));
            }
        }
        if min == max {
            return Ok(Step::Next);
        }
        if reptype == REPTYPE_MIN {
            return Ok(self.try_rest(st, RM202));
        }
        let start = st.fr().eptr();
        st.fm().char_repeat().set_start_eptr(start);
        for _ in min..max {
            if !self.wide_char_step(st) {
                self.check_partial(st)?;
                break;
            }
        }
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        Ok(self.wide_char_back(st))
    }

    /// `RM202`, a minimizing repeat of a character of several code units.
    pub(super) fn wide_char_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> StepResult {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !st.fm().char_repeat().count_up() {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        if !self.wide_char_step(st) {
            self.check_partial(st)?;
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        Ok(self.try_rest(st, RM202))
    }

    /// The backing off of a maximizing repeat of a character of several
    /// code units. The last try goes on in this frame.
    fn wide_char_back(&mut self, st: &mut Stack<'_>) -> Step {
        if st.fr().eptr() <= st.fr().char_repeat().start_eptr() {
            return Step::Next;
        }
        self.try_rest(st, RM203)
    }

    /// `RM203`, after a try of a maximizing repeat of a character of several
    /// code units.
    pub(super) fn wide_char_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Step {
        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        let eptr = back_char(self.subject, st.fr().eptr() - 1);
        st.fm().set_eptr(eptr);
        self.wide_char_back(st)
    }

    /// Tells whether the subject has the repeated character or its other
    /// case at its position.
    fn is_repeated_char(&self, st: &Stack<'_>, caseless: bool) -> bool {
        let cc = self.subject[st.fr().eptr()].to_u32();
        let repeat = st.fr().char_repeat();
        cc == repeat.c() || (caseless && cc == repeat.oc())
    }

    /// A repeat of a character of one code unit in either case. In 8-bit
    /// UTF mode the character is below 128. In 16 and 32 bits a code unit
    /// above 127 is a character with the cases of Unicode in UTF mode too.
    fn caseless_char_repeat(&mut self, st: &mut Stack<'_>, reptype: u8) -> StepResult {
        let c = st.fr().char_repeat().c();
        let oc = if U::unicode_case(self.utf, self.ucp) && c > 127 {
            ucd_othercase(c)
        } else {
            self.fcc(c)
        };
        st.fm().char_repeat().set_oc(oc);
        self.char_repeat_tail(st, true, reptype)
    }

    /// A repeat of a character of one code unit with its case.
    fn caseful_char_repeat(&mut self, st: &mut Stack<'_>, reptype: u8) -> StepResult {
        self.char_repeat_tail(st, false, reptype)
    }

    /// The common part of the repeats of a character of one code unit. A
    /// caseful mismatch leaves the position after the character, as in the
    /// original.
    fn char_repeat_tail(&mut self, st: &mut Stack<'_>, caseless: bool, reptype: u8) -> StepResult {
        let repeat = st.fr().char_repeat();
        let (min, max) = (repeat.min(), repeat.max());
        for _ in 0..min {
            if let Some(outcome) = self.char_min_step(st, caseless) {
                return outcome;
            }
        }
        if min == max {
            return Ok(Step::Next);
        }
        if reptype == REPTYPE_MIN {
            return self.char_min_try(st, caseless);
        }
        let start = st.fr().eptr();
        st.fm().char_repeat().set_start_eptr(start);
        for _ in min..max {
            if st.fr().eptr() >= self.mb.end_subject {
                self.scheck_partial(st)?;
                break;
            }
            if !self.is_repeated_char(st, caseless) {
                break;
            }
            st.fm().add_eptr(1);
        }
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        self.char_back(st, caseless)
    }

    /// One character of the least count. Gives the outcome of a failure.
    fn char_min_step(&mut self, st: &mut Stack<'_>, caseless: bool) -> Option<StepResult> {
        if st.fr().eptr() >= self.mb.end_subject {
            return Some(
                self.scheck_partial(st)
                    .map(|()| Step::Return(MATCH_NOMATCH)),
            );
        }
        let found = self.is_repeated_char(st, caseless);
        if found || !caseless {
            st.fm().add_eptr(1);
        }
        (!found).then_some(Ok(Step::Return(MATCH_NOMATCH)))
    }

    /// `RM25` and `RM27`, after a try of a minimizing repeat of a character.
    pub(super) fn char_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> StepResult {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !st.fm().char_repeat().count_up() {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        let caseless = st.fr().op() >= OP_STARI;
        if let Some(outcome) = self.char_min_step(st, caseless) {
            return outcome;
        }
        self.char_min_try(st, caseless)
    }

    /// Tries the rest of the pattern after a minimizing repeat of a
    /// character.
    #[inline(never)]
    fn char_min_try(&mut self, st: &mut Stack<'_>, caseless: bool) -> StepResult {
        self.lazy_try(st, if caseless { RM25 } else { RM27 }, move |m, st| {
            if !st.fm().char_repeat().count_up() {
                return Some(Ok(Step::Return(MATCH_NOMATCH)));
            }
            m.char_min_step(st, caseless)
        })
    }

    /// The backing off of a maximizing repeat of a character of one code
    /// unit.
    fn char_back(&mut self, st: &mut Stack<'_>, caseless: bool) -> StepResult {
        if st.fr().eptr() <= st.fr().char_repeat().start_eptr() {
            return Ok(Step::Next);
        }
        if !self.peekable(st.fr().ecode()) {
            return Ok(self.try_rest(st, if caseless { RM26 } else { RM28 }));
        }
        self.char_back_loop(st, caseless)
    }

    /// The backing off before a simple opcode. A try that fails in the
    /// simple opcodes after the repeat is counted as a frame that is not
    /// made.
    #[inline(never)]
    fn char_back_loop(&mut self, st: &mut Stack<'_>, caseless: bool) -> StepResult {
        let hot = self.hot();
        loop {
            if st.fr().eptr() <= st.fr().char_repeat().start_eptr() {
                return Ok(Step::Next);
            }
            if let Some(start) = self.rest_start(st, &hot)? {
                return Ok(self.rmatch_at(start, if caseless { RM26 } else { RM28 }, 0));
            }
            // A try that fails at once backs off as its resume does.
            st.fm().sub_eptr(1);
        }
    }

    /// `RM26` and `RM28`, after a try of a maximizing repeat of a character.
    /// The position moves back before the result is looked at.
    pub(super) fn char_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> StepResult {
        st.fm().sub_eptr(1);
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        let caseless = st.fr().op() >= OP_STARI;
        self.char_back(st, caseless)
    }

    /// The repeats of a character that must not match, `OP_NOTSTAR` to
    /// `OP_NOTPOSUPTOI`.
    pub(super) fn not_repeat(&mut self, st: &mut Stack<'_>, op: u8) -> StepResult {
        let caseless = op >= OP_NOTSTARI;
        let first = if caseless { OP_NOTSTARI } else { OP_NOTSTAR };
        let (min, max, reptype, mut ecode) = self.single_repeat(st, op, first);
        let c = get_char_inc(self.code, &mut ecode, self.utf);
        let oc = if (self.utf || self.ucp) && c > 127 {
            ucd_othercase(c)
        } else {
            self.fcc(c)
        };
        let mut frame = st.fm();
        frame.set_ecode(ecode);
        let mut repeat = frame.charnot_repeat();
        repeat.set_min(min);
        repeat.set_max(max);
        repeat.set_c(c);
        repeat.set_oc(oc);

        for _ in 0..min {
            if let Some(outcome) = self.not_min_step(st, caseless) {
                return outcome;
            }
        }
        if min == max {
            return Ok(Step::Next);
        }
        if reptype == REPTYPE_MIN {
            return Ok(self.try_rest(st, self.not_rm(caseless, true)));
        }
        let start = st.fr().eptr();
        st.fm().charnot_repeat().set_start_eptr(start);
        for _ in min..max {
            let eptr = st.fr().eptr();
            if eptr >= self.mb.end_subject {
                self.scheck_partial(st)?;
                break;
            }
            let (d, length) = get_char_len(self.subject, eptr, self.utf);
            if self.is_not_char(st, d, caseless) {
                break;
            }
            st.fm().add_eptr(length);
        }
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        Ok(self.not_back(st, caseless))
    }

    /// The return identifier of a NOT repeat for its kind.
    fn not_rm(&self, caseless: bool, minimize: bool) -> u8 {
        match (self.utf, caseless, minimize) {
            (true, true, true) => RM204,
            (true, true, false) => RM205,
            (true, false, true) => RM206,
            (true, false, false) => RM207,
            (false, true, true) => RM29,
            (false, true, false) => RM30,
            (false, false, true) => RM31,
            (false, false, false) => RM32,
        }
    }

    /// Tells whether a character is the one that must not match.
    fn is_not_char(&self, st: &Stack<'_>, d: u32, caseless: bool) -> bool {
        let repeat = st.fr().charnot_repeat();
        d == repeat.c() || (caseless && d == repeat.oc())
    }

    /// One character of the least count of a NOT repeat. Gives the outcome
    /// of a failure. The position after a failure is where the original
    /// leaves it.
    fn not_min_step(&mut self, st: &mut Stack<'_>, caseless: bool) -> Option<StepResult> {
        let eptr = st.fr().eptr();
        if eptr >= self.mb.end_subject {
            return Some(
                self.scheck_partial(st)
                    .map(|()| Step::Return(MATCH_NOMATCH)),
            );
        }
        let mut after = eptr;
        let d = get_char_inc(self.subject, &mut after, self.utf);
        let bad = self.is_not_char(st, d, caseless);
        if !bad || self.utf || !caseless {
            st.fm().set_eptr(after);
        }
        bad.then_some(Ok(Step::Return(MATCH_NOMATCH)))
    }

    /// `RM29`, `RM31`, `RM204` and `RM206`, after a try of a minimizing NOT
    /// repeat.
    pub(super) fn not_min_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> StepResult {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !st.fm().charnot_repeat().count_up() {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        let caseless = st.fr().op() >= OP_NOTSTARI;
        if let Some(outcome) = self.not_min_step(st, caseless) {
            return outcome;
        }
        Ok(self.try_rest(st, self.not_rm(caseless, true)))
    }

    /// The backing off of a maximizing NOT repeat.
    fn not_back(&mut self, st: &mut Stack<'_>, caseless: bool) -> Step {
        if st.fr().eptr() <= st.fr().charnot_repeat().start_eptr() {
            return Step::Next;
        }
        self.try_rest(st, self.not_rm(caseless, false))
    }

    /// `RM30`, `RM32`, `RM205` and `RM207`, after a try of a maximizing NOT
    /// repeat.
    pub(super) fn not_max_resume(&mut self, st: &mut Stack<'_>, rrc: i32) -> Step {
        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        let mut eptr = st.fr().eptr() - 1;
        if self.utf {
            eptr = back_char(self.subject, eptr);
        }
        st.fm().set_eptr(eptr);
        let caseless = st.fr().op() >= OP_NOTSTARI;
        self.not_back(st, caseless)
    }
}

/// The helpers above for the opcodes that still reach the frames through
/// the matcher.
impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    pub(super) fn single_repeat(&mut self, op: u8, first: u8) -> (u32, u32, u8, usize) {
        let (core, st) = self.view();
        core.single_repeat(&st, op, first)
    }

    pub(super) fn try_rest(&mut self, rm: u8) -> Step {
        let (core, st) = self.view();
        core.try_rest(&st, rm)
    }
}
