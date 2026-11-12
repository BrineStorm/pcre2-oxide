//! Repeats of character types, such as `\d+` and `.*`. After the cases of
//! `match()` in pcre2_match.c from `OP_TYPEEXACT` to `OP_TYPEMINQUERY`.
//!
//! The repeats of Unicode properties and of `\X` are in `repeat_prop`. The
//! other repeats in UTF mode come with the stage for UTF.

use super::engine::*;
use super::repeat_char::{REPTYPE_MIN, REPTYPE_POS};
use crate::consts::*;
use crate::internal::*;
use crate::utf::back_char;
use crate::xclass::{is_hspace, is_vspace};

impl Matcher<'_> {
    /// Tells whether a character has a type that the tables or the lists of
    /// spaces define, from `OP_NOT_DIGIT` to `OP_VSPACE` without `OP_ANY`
    /// to `OP_ANYNL`.
    fn has_type(&self, ctype: u8, fc: u32) -> bool {
        let table = |bit: u8| fc <= 255 && self.ctypes(fc) & bit != 0;
        match ctype {
            OP_NOT_DIGIT => !table(CTYPE_DIGIT),
            OP_DIGIT => table(CTYPE_DIGIT),
            OP_NOT_WHITESPACE => !table(CTYPE_SPACE),
            OP_WHITESPACE => table(CTYPE_SPACE),
            OP_NOT_WORDCHAR => !table(CTYPE_WORD),
            OP_WORDCHAR => table(CTYPE_WORD),
            OP_NOT_HSPACE => !is_hspace(fc),
            OP_HSPACE => is_hspace(fc),
            OP_NOT_VSPACE => !is_vspace(fc),
            _ => is_vspace(fc),
        }
    }

    /// Tells whether a character after a newline sequence of `\R` may stand
    /// in it alone. CR may have an LF after it.
    fn is_anynl(&self, fc: u8) -> bool {
        match fc {
            b'\r' | b'\n' => true,
            0x0b | 0x0c | 0x85 => u32::from(self.mb.bsr_convention) != PCRE2_BSR_ANYCRLF,
            _ => false,
        }
    }

    /// The repeats of a character type, `OP_TYPESTAR` to `OP_TYPEPOSUPTO`.
    pub(super) fn type_repeat(&mut self, op: u8) -> Outcome {
        let (min, max, reptype, ecode) = self.single_repeat(op, OP_TYPESTAR);
        let ctype = self.op_at(ecode);
        let frame = self.fm();
        frame.ecode = ecode + 1;
        frame.locals.min = min;
        frame.locals.max = max;
        frame.locals.c = u32::from(ctype);
        match ctype {
            OP_PROP | OP_NOTPROP => return self.prop_repeat(reptype),
            OP_EXTUNI => return self.extuni_repeat(reptype),
            _ if self.utf => return Err(ERROR_MATCH_NOT_IMPLEMENTED),
            _ => {}
        }

        if let Some(outcome) = self.type_min_count(ctype, min) {
            return outcome;
        }
        if min == max {
            return Ok(Step::Next);
        }
        if reptype == REPTYPE_MIN {
            return Ok(self.try_rest(RM33));
        }
        self.fm().locals.start_eptr = self.fr().eptr;
        self.type_max_scan(ctype, max - min)?;
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        Ok(self.type_back())
    }

    /// Matches the least count of a type repeat. Gives the outcome of a
    /// failure. The position after a failure is where the original leaves
    /// it.
    fn type_min_count(&mut self, ctype: u8, min: u32) -> Option<Outcome> {
        const NOMATCH: Option<Outcome> = Some(Ok(Step::Return(MATCH_NOMATCH)));
        let end = self.mb.end_subject;
        if matches!(ctype, OP_ALLANY | OP_ANYBYTE) {
            let eptr = self.fr().eptr;
            if eptr + min as usize > end {
                return Some(self.scheck_partial().map(|()| Step::Return(MATCH_NOMATCH)));
            }
            self.fm().eptr = eptr + min as usize;
            return None;
        }
        for _ in 0..min {
            let eptr = self.fr().eptr;
            if eptr >= end {
                return Some(self.scheck_partial().map(|()| Step::Return(MATCH_NOMATCH)));
            }
            let fc = self.subject[eptr];
            match ctype {
                OP_ANY => {
                    if self.is_newline(eptr) {
                        return NOMATCH;
                    }
                    if let Err(rc) = self.partial_crlf(eptr) {
                        return Some(Err(rc));
                    }
                    self.fm().eptr = eptr + 1;
                }
                OP_ANYNL => {
                    self.fm().eptr = eptr + 1;
                    if !self.is_anynl(fc) {
                        return NOMATCH;
                    }
                    if fc == b'\r' && eptr + 1 < end && self.subject[eptr + 1] == b'\n' {
                        self.fm().eptr = eptr + 2;
                    }
                }
                // The spaces look at the character after moving past it.
                OP_NOT_HSPACE..=OP_VSPACE => {
                    self.fm().eptr = eptr + 1;
                    if !self.has_type(ctype, u32::from(fc)) {
                        return NOMATCH;
                    }
                }
                _ => {
                    if !self.has_type(ctype, u32::from(fc)) {
                        return NOMATCH;
                    }
                    self.fm().eptr = eptr + 1;
                }
            }
        }
        None
    }

    /// `RM33`, after a try of a minimizing type repeat.
    pub(super) fn type_min_resume(&mut self, rrc: i32) -> Outcome {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !self.count_up() {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        let eptr = self.fr().eptr;
        let end = self.mb.end_subject;
        if eptr >= end {
            self.scheck_partial()?;
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        let ctype = self.fr().locals.c as u8;
        if ctype == OP_ANY && self.is_newline(eptr) {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        let fc = self.subject[eptr];
        self.fm().eptr = eptr + 1;
        let ok = match ctype {
            OP_ANY => {
                // A CR at the end may start a CRLF.
                let nl = self.mb.newline;
                if self.mb.partial != 0
                    && eptr + 1 >= end
                    && nl.nltype == crate::newline::NLTYPE_FIXED
                    && nl.nllen == 2
                    && fc == nl.nl[0]
                {
                    self.hit_end()?;
                }
                true
            }
            OP_ALLANY | OP_ANYBYTE => true,
            OP_ANYNL => {
                if fc == b'\r' && eptr + 1 < end && self.subject[eptr + 1] == b'\n' {
                    self.fm().eptr = eptr + 2;
                }
                self.is_anynl(fc)
            }
            _ => self.has_type(ctype, u32::from(fc)),
        };
        if !ok {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        Ok(self.try_rest(RM33))
    }

    /// Takes as many characters of a type as a maximizing repeat may, up to
    /// `count` more.
    fn type_max_scan(&mut self, ctype: u8, count: u32) -> Result<(), i32> {
        let end = self.mb.end_subject;
        if matches!(ctype, OP_ALLANY | OP_ANYBYTE) {
            let eptr = self.fr().eptr;
            if count as usize > end - eptr {
                self.fm().eptr = end;
                self.scheck_partial()?;
            } else {
                self.fm().eptr = eptr + count as usize;
            }
            return Ok(());
        }
        for _ in 0..count {
            let eptr = self.fr().eptr;
            if eptr >= end {
                self.scheck_partial()?;
                break;
            }
            let fc = self.subject[eptr];
            match ctype {
                OP_ANY => {
                    if self.is_newline(eptr) {
                        break;
                    }
                    self.partial_crlf(eptr)?;
                }
                OP_ANYNL => {
                    if fc == b'\r' {
                        // A CR at the end is taken without a check for a
                        // partial match, as in the original.
                        self.fm().eptr = eptr + 1;
                        if eptr + 1 >= end {
                            break;
                        }
                        if self.subject[eptr + 1] == b'\n' {
                            self.fm().eptr = eptr + 2;
                        }
                        continue;
                    }
                    if !self.is_anynl(fc) {
                        break;
                    }
                }
                _ => {
                    if !self.has_type(ctype, u32::from(fc)) {
                        break;
                    }
                }
            }
            self.fm().eptr = eptr + 1;
        }
        Ok(())
    }

    /// The backing off of a maximizing type repeat. The last try goes on in
    /// this frame. After `\C` in UTF mode the start of the run may be inside
    /// a character, so a position before it ends the run too.
    pub(super) fn type_back(&mut self) -> Step {
        if self.fr().eptr <= self.fr().locals.start_eptr {
            return Step::Next;
        }
        let rm = match self.fr().locals.c as u8 {
            OP_PROP | OP_NOTPROP => RM221,
            _ => RM34,
        };
        self.try_rest(rm)
    }

    /// `RM34` and `RM221`, after a try of a maximizing repeat of a type or
    /// of a property. `\R` backs off over a CRLF as a whole.
    pub(super) fn type_max_resume(&mut self, rrc: i32) -> Step {
        if rrc != MATCH_NOMATCH {
            return Step::Return(rrc);
        }
        let mut eptr = self.fr().eptr - 1;
        if self.utf {
            eptr = back_char(self.subject, eptr);
        }
        if self.fr().locals.c as u8 == OP_ANYNL
            && eptr > self.fr().locals.start_eptr
            && self.subject[eptr] == b'\n'
            && self.subject[eptr - 1] == b'\r'
        {
            eptr -= 1;
        }
        self.fm().eptr = eptr;
        self.type_back()
    }
}
