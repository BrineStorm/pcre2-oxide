//! Repeats of Unicode properties and of `\X`, such as `\p{L}+` and `\X*?`.
//! After the parts for `OP_PROP`, `OP_NOTPROP` and `OP_EXTUNI` in the code
//! of `match()` in pcre2_match.c at `REPEATTYPE`. They are the same with
//! and without UTF mode.
//!
//! The original has a loop of its own for every type of property. Here one
//! loop asks the test that `OP_PROP` alone uses.

use super::engine::*;
use super::property::has_prop;
use super::repeat_char::{REPTYPE_MIN, REPTYPE_POS};
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, get_char_len};
use crate::consts::PCRE2_ERROR_INTERNAL;
use crate::internal::*;
use crate::ucd::{get_ucd, ucd_graphbreak, UCP_GBTABLE, UCP_GENTYPE, UCP_LL, UCP_LT, UCP_LU};

/// The place where a minimizing repeat of a property resumes, with the
/// number that the original has for the type of the property. A type that
/// `\p` cannot give has none, and the original reports an internal error
/// for it.
fn prop_min_resume_point(ptype: u8) -> Option<u8> {
    Some(match ptype {
        PT_LAMP => RM208,
        PT_GC => RM209,
        PT_PC => RM210,
        PT_SC => RM211,
        PT_ALNUM => RM212,
        PT_SPACE | PT_PXSPACE => RM213,
        PT_WORD => RM214,
        PT_CLIST => RM215,
        PT_UCNC => RM216,
        PT_BOOL => RM222,
        PT_BIDICL => RM223,
        PT_SCX => RM224,
        _ => return None,
    })
}

impl<U: CodeUnit> Matcher<'_, U> {
    /// Tells whether a character passes the property test of the repeat in
    /// the current frame. The frame has the opcode of the test in `c`, the
    /// type of the property in `byte1` and its value in `byte2`. The
    /// original keeps the type out of the frame and has a resume point for
    /// each type instead.
    fn passes_prop(&self, fc: u32) -> Result<bool, i32> {
        let locals = &self.fr().locals;
        let has = has_prop(fc, locals.byte1, locals.byte2).ok_or(PCRE2_ERROR_INTERNAL)?;
        Ok(has != (locals.c as u8 == OP_NOTPROP))
    }

    /// One character of the least count or of a minimizing repeat. Gives
    /// the outcome of a failure. A character that fails the test leaves
    /// the position after it, as in the original.
    fn prop_step(&mut self) -> Option<Outcome> {
        if let Err(outcome) = self.need_char() {
            return Some(outcome);
        }
        let fc = self.next_char();
        match self.passes_prop(fc) {
            Ok(true) => None,
            Ok(false) => Some(Ok(Step::Return(MATCH_NOMATCH))),
            Err(rc) => Some(Err(rc)),
        }
    }

    /// A repeat of `OP_PROP` or `OP_NOTPROP`. The counts and the opcode of
    /// the test are in the frame, and the code position is at the type of
    /// the property.
    pub(super) fn prop_repeat(&mut self, reptype: u8) -> Outcome {
        let ecode = self.fr().ecode;
        let ptype = self.op(ecode);
        let value = self.op(ecode + 1);
        let frame = self.fm();
        frame.ecode = ecode + 2;
        frame.locals.byte1 = ptype;
        frame.locals.byte2 = value;
        let (min, max) = (frame.locals.min, frame.locals.max);

        // A repeat of no characters never looks at the type.
        if max == 0 {
            return Ok(Step::Next);
        }
        let Some(min_resume) = prop_min_resume_point(ptype) else {
            return Err(PCRE2_ERROR_INTERNAL);
        };
        for _ in 0..min {
            if let Some(outcome) = self.prop_step() {
                return outcome;
            }
        }
        if min == max {
            return Ok(Step::Next);
        }
        if reptype == REPTYPE_MIN {
            return Ok(self.try_rest(min_resume));
        }

        self.fm().locals.start_eptr = self.fr().eptr;
        // The test of the property is read once, and the position lives in
        // a local until the run ends. The common types have loops of their
        // own, as in the original.
        let locals = self.fr().locals;
        let (ptype, value) = (locals.byte1, locals.byte2);
        let negated = locals.c as u8 == OP_NOTPROP;
        let (start, count) = (self.fr().eptr, max - min);
        let (eptr, at_end) = match ptype {
            PT_GC => self.prop_run(start, count, negated, |c| {
                UCP_GENTYPE[usize::from(get_ucd(c).chartype)] == value
            }),
            PT_PC => self.prop_run(start, count, negated, |c| get_ucd(c).chartype == value),
            PT_SC => self.prop_run(start, count, negated, |c| get_ucd(c).script == value),
            PT_LAMP => self.prop_run(start, count, negated, |c| {
                matches!(get_ucd(c).chartype, UCP_LU | UCP_LL | UCP_LT)
            }),
            _ => {
                has_prop(0, ptype, value).ok_or(PCRE2_ERROR_INTERNAL)?;
                self.prop_run(start, count, negated, |c| {
                    has_prop(c, ptype, value).unwrap_or(false)
                })
            }
        };
        self.fm().eptr = eptr;
        if at_end {
            self.scheck_partial()?;
        }
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        // The backing off is the one of the other character types, with
        // `RM221`.
        self.type_back()
    }

    /// Moves past up to `count` characters that pass the test, or fail it
    /// when `negated`. Gives the position and whether the end of the
    /// subject stopped the run.
    #[inline(always)]
    fn prop_run(
        &self,
        mut eptr: usize,
        count: u32,
        negated: bool,
        test: impl Fn(u32) -> bool,
    ) -> (usize, bool) {
        let end = self.mb.end_subject;
        for _ in 0..count {
            if eptr >= end {
                return (eptr, true);
            }
            let (fc, length) = get_char_len(self.subject, eptr, self.utf);
            if test(fc) == negated {
                break;
            }
            eptr += length;
        }
        (eptr, false)
    }

    /// `RM208` to `RM216` and `RM222` to `RM224`, after a try of a
    /// minimizing repeat of a property.
    pub(super) fn prop_min_resume(&mut self, rm: u8, rrc: i32) -> Outcome {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !self.count_up() {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        if let Some(outcome) = self.prop_step() {
            return outcome;
        }
        Ok(self.try_rest(rm))
    }

    /// A repeat of `OP_EXTUNI`. The counts are in the frame.
    pub(super) fn extuni_repeat(&mut self, reptype: u8) -> Outcome {
        let (min, max) = (self.fr().locals.min, self.fr().locals.max);
        for _ in 0..min {
            if let Some(outcome) = self.extuni_step() {
                return outcome;
            }
        }
        if min == max {
            return Ok(Step::Next);
        }
        if reptype == REPTYPE_MIN {
            return Ok(self.try_rest(RM217));
        }

        self.fm().locals.start_eptr = self.fr().eptr;
        for _ in min..max {
            // The end of the subject ends the run without a failure.
            if self.fr().eptr >= self.mb.end_subject {
                self.scheck_partial()?;
                break;
            }
            if let Some(outcome) = self.extuni_step() {
                return outcome;
            }
        }
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        Ok(self.extuni_back())
    }

    /// `RM217`, after a try of a minimizing repeat of `\X`.
    pub(super) fn extuni_min_resume(&mut self, rrc: i32) -> Outcome {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !self.count_up() {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        if let Some(outcome) = self.extuni_step() {
            return outcome;
        }
        Ok(self.try_rest(RM217))
    }

    /// The backing off of a maximizing repeat of `\X`. The last try goes
    /// on in this frame. After `\C` in UTF mode the start of the run may be
    /// inside a character, so a position before it ends the run too.
    fn extuni_back(&mut self) -> Step {
        if self.fr().eptr <= self.fr().locals.start_eptr {
            return Step::Next;
        }
        self.try_rest(RM219)
    }

    /// The character that starts at or before a position and its start.
    fn char_back_from(&self, ptr: usize) -> (u32, usize) {
        let start = if self.utf {
            back_char(self.subject, ptr)
        } else {
            ptr
        };
        (get_char_len(self.subject, start, self.utf).0, start)
    }

    /// `RM219`, after a try of a maximizing repeat of `\X`. The repeat
    /// gives back a whole grapheme cluster. It moves back over one
    /// character and then over the characters before it for as long as no
    /// break is allowed between two of them.
    pub(super) fn extuni_max_resume(&mut self, rrc: i32) -> Step {
        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        let start_eptr = self.fr().locals.start_eptr;
        let (fc, mut eptr) = self.char_back_from(self.fr().eptr - 1);
        let mut rgb = ucd_graphbreak(fc);
        while eptr > start_eptr {
            let (fc, fptr) = self.char_back_from(eptr - 1);
            let lgb = ucd_graphbreak(fc);
            if UCP_GBTABLE[usize::from(lgb)] & (1 << rgb) == 0 {
                break;
            }
            eptr = fptr;
            rgb = lgb;
        }
        self.fm().eptr = eptr;
        self.extuni_back()
    }
}
