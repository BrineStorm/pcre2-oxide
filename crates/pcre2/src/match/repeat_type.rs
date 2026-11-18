//! Repeats of character types, such as `\d+` and `.*`. After the cases of
//! `match()` in pcre2_match.c from `OP_TYPEEXACT` to `OP_TYPEMINQUERY`.
//!
//! The original has separate code for UTF mode. Here one loop serves both
//! modes where they differ only in the reading of a character, and the
//! places where UTF mode behaves in its own way say so. The repeats of
//! Unicode properties and of `\X` are in `repeat_prop`.

use super::engine::*;
use super::repeat_char::{REPTYPE_MIN, REPTYPE_POS};
use crate::code_unit::CodeUnit;
use crate::code_unit::{back_char, get_char_len};
use crate::consts::*;
use crate::internal::*;
use crate::newline::NLTYPE_FIXED;
use crate::xclass::{is_hspace, is_vspace};

/// The bit in the table of character types for a type from `OP_NOT_DIGIT`
/// to `OP_WORDCHAR`.
fn type_bit(ctype: u8) -> u8 {
    match ctype {
        OP_NOT_DIGIT | OP_DIGIT => CTYPE_DIGIT,
        OP_NOT_WHITESPACE | OP_WHITESPACE => CTYPE_SPACE,
        _ => CTYPE_WORD,
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// Tells whether a character has a type that the tables or the lists of
    /// spaces define, from `OP_NOT_DIGIT` to `OP_VSPACE` without `OP_ANY`
    /// to `OP_ANYNL`. Another opcode gives nothing, and the original
    /// reports an internal error for it.
    #[inline(always)]
    fn has_type(&self, ctype: u8, fc: u32) -> Option<bool> {
        let table = |bit: u8| fc <= 255 && self.ctypes(fc) & bit != 0;
        Some(match ctype {
            OP_NOT_DIGIT => !table(CTYPE_DIGIT),
            OP_DIGIT => table(CTYPE_DIGIT),
            OP_NOT_WHITESPACE => !table(CTYPE_SPACE),
            OP_WHITESPACE => table(CTYPE_SPACE),
            OP_NOT_WORDCHAR => !table(CTYPE_WORD),
            OP_WORDCHAR => table(CTYPE_WORD),
            OP_NOT_HSPACE => !is_hspace(fc),
            OP_HSPACE => is_hspace(fc),
            OP_NOT_VSPACE => !is_vspace(fc),
            OP_VSPACE => is_vspace(fc),
            _ => return None,
        })
    }

    /// Tells whether a character after a newline sequence of `\R` may stand
    /// in it alone. CR may have an LF after it.
    fn is_anynl(&self, fc: u32) -> bool {
        match fc {
            0x0d | 0x0a => true,
            0x0b | 0x0c | 0x85 | 0x2028 | 0x2029 => {
                u32::from(self.mb.bsr_convention) != PCRE2_BSR_ANYCRLF
            }
            _ => false,
        }
    }

    /// The position after the character at a position, for `.` and for the
    /// types that do not look at the whole character. In UTF mode it is
    /// after the code units that continue the character, `ACROSSCHAR`.
    fn after_any(&self, eptr: usize) -> usize {
        if self.utf {
            self.across_char(eptr + 1)
        } else {
            eptr + 1
        }
    }

    /// The place where a minimizing type repeat resumes, with the number
    /// of the original for the mode.
    fn type_min_resume_point(&self) -> u8 {
        if self.utf {
            RM218
        } else {
            RM33
        }
    }

    /// The repeats of a character type, `OP_TYPESTAR` to `OP_TYPEPOSUPTO`.
    pub(super) fn type_repeat(&mut self, op: u8) -> Outcome {
        let (min, max, reptype, ecode) = self.single_repeat(op, OP_TYPESTAR);
        let ctype = self.op(ecode);
        let mut frame = self.fm();
        frame.set_ecode(ecode + 1);
        let mut repeat = frame.type_repeat();
        repeat.set_min(min);
        repeat.set_max(max);
        repeat.set_ctype(u32::from(ctype));
        match ctype {
            OP_PROP | OP_NOTPROP => return self.prop_repeat(reptype),
            OP_EXTUNI => return self.extuni_repeat(reptype),
            _ => {}
        }

        if let Some(outcome) = self.type_min_count(ctype, min) {
            return outcome;
        }
        if min == max {
            return Ok(Step::Next);
        }
        if reptype == REPTYPE_MIN {
            return self.type_min_try();
        }
        let start = self.fr().eptr();
        self.fm().type_repeat().set_start_eptr(start);
        self.type_max_scan(ctype, min, max)?;
        if reptype == REPTYPE_POS {
            return Ok(Step::Next);
        }
        self.type_back()
    }

    /// Matches the least count of a type repeat. Gives the outcome of a
    /// failure. The position after a failure is where the original leaves
    /// it, which differs between the types and between the modes.
    fn type_min_count(&mut self, ctype: u8, min: u32) -> Option<Outcome> {
        const NOMATCH: Option<Outcome> = Some(Ok(Step::Return(MATCH_NOMATCH)));
        let end = self.mb.end_subject;
        let utf = self.utf;

        // Code units are taken all at once. `\C` in UTF mode fails without
        // a check for a partial match, as in the original.
        if ctype == OP_ANYBYTE || (ctype == OP_ALLANY && !utf) {
            let eptr = self.fr().eptr();
            if min as usize > end.saturating_sub(eptr) {
                if utf {
                    return NOMATCH;
                }
                return Some(self.scheck_partial().map(|()| Step::Return(MATCH_NOMATCH)));
            }
            self.fm().set_eptr(eptr + min as usize);
            return None;
        }

        // The least count in UTF mode looks at the first code unit for the
        // types of the tables and gives a type to the ones below 128 only.
        let limit = if utf { 128 } else { 256 };
        for _ in 0..min {
            let eptr = self.fr().eptr();
            if eptr >= end {
                return Some(self.scheck_partial().map(|()| Step::Return(MATCH_NOMATCH)));
            }
            let cc = self.subject[eptr].to_u32();
            let in_table = cc < limit && self.ctypes(cc) & type_bit(ctype) != 0;
            match ctype {
                // `OP_ALLANY` comes here in UTF mode only.
                OP_ANY | OP_ALLANY => {
                    if ctype == OP_ANY {
                        if self.is_newline(eptr) {
                            return NOMATCH;
                        }
                        if let Err(rc) = self.partial_crlf(eptr) {
                            return Some(Err(rc));
                        }
                    }
                    let after = self.after_any(eptr);
                    self.fm().set_eptr(after);
                }
                OP_ANYNL => {
                    let fc = self.next_char();
                    if !self.is_anynl(fc) {
                        return NOMATCH;
                    }
                    let after = self.fr().eptr();
                    if fc == 0x0d && after < end && self.subject[after].to_u32() == 0x0a {
                        self.fm().set_eptr(after + 1);
                    }
                }
                // The spaces look at the character after moving past it.
                OP_NOT_HSPACE..=OP_VSPACE => {
                    let fc = self.next_char();
                    if self.has_type(ctype, fc) != Some(true) {
                        return NOMATCH;
                    }
                }
                // In UTF mode `\D` reads its character before the test, so
                // a digit leaves the position after it.
                OP_NOT_DIGIT => {
                    if in_table {
                        if utf {
                            self.fm().set_eptr(eptr + 1);
                        }
                        return NOMATCH;
                    }
                    self.next_char();
                }
                OP_NOT_WHITESPACE | OP_NOT_WORDCHAR => {
                    if in_table {
                        return NOMATCH;
                    }
                    let after = self.after_any(eptr);
                    self.fm().set_eptr(after);
                }
                OP_DIGIT | OP_WHITESPACE | OP_WORDCHAR => {
                    if !in_table {
                        return NOMATCH;
                    }
                    self.fm().set_eptr(eptr + 1);
                }
                _ => return Some(Err(PCRE2_ERROR_INTERNAL)),
            }
        }
        None
    }

    /// `RM33` and `RM218`, after a try of a minimizing type repeat. In UTF
    /// mode it reads a whole character for every type, also for `\C`.
    pub(super) fn type_min_resume(&mut self, rrc: i32) -> Outcome {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        if !self.type_min_next()? {
            return Ok(Step::Return(MATCH_NOMATCH));
        }
        self.type_min_try()
    }

    /// Tries the rest of the pattern after a minimizing type repeat.
    #[inline(never)]
    fn type_min_try(&mut self) -> Outcome {
        self.lazy_try(self.type_min_resume_point(), |m| match m.type_min_next() {
            Ok(true) => None,
            Ok(false) => Some(Ok(Step::Return(MATCH_NOMATCH))),
            Err(rc) => Some(Err(rc)),
        })
    }

    /// Takes one more character for a minimizing type repeat after a try
    /// of the rest that failed. False when the repeat can take no more.
    #[inline(always)]
    fn type_min_next(&mut self) -> Result<bool, i32> {
        if !self.fm().type_repeat().count_up() {
            return Ok(false);
        }
        let eptr = self.fr().eptr();
        let end = self.mb.end_subject;
        if eptr >= end {
            self.scheck_partial()?;
            return Ok(false);
        }
        let ctype = self.fr().type_repeat().ctype() as u8;
        if ctype == OP_ANY && self.is_newline(eptr) {
            return Ok(false);
        }
        let fc = self.next_char();
        let after = self.fr().eptr();
        let ok = match ctype {
            OP_ANY => {
                // A CR at the end may start a CRLF.
                let nl = self.mb.newline;
                if self.mb.partial != 0
                    && after >= end
                    && nl.nltype == NLTYPE_FIXED
                    && nl.nllen == 2
                    && fc == u32::from(nl.nl[0])
                {
                    self.hit_end()?;
                }
                true
            }
            OP_ALLANY | OP_ANYBYTE => true,
            OP_ANYNL => {
                if fc == 0x0d && after < end && self.subject[after].to_u32() == 0x0a {
                    self.fm().set_eptr(after + 1);
                }
                self.is_anynl(fc)
            }
            _ => self.has_type(ctype, fc).ok_or(PCRE2_ERROR_INTERNAL)?,
        };
        Ok(ok)
    }

    /// Takes as many characters of a type as a maximizing repeat may, from
    /// the least count up to the greatest.
    fn type_max_scan(&mut self, ctype: u8, min: u32, max: u32) -> Result<(), i32> {
        let end = self.mb.end_subject;
        let utf = self.utf;
        let count = max - min;

        let units = match ctype {
            // Code units are taken all at once.
            OP_ANYBYTE => Some(count as usize),
            OP_ALLANY if !utf => Some(count as usize),
            // An unlimited repeat in UTF mode takes the rest of the subject
            // without a look at its characters.
            OP_ALLANY if max == u32::MAX => Some(usize::MAX),
            _ => None,
        };
        if let Some(units) = units {
            let eptr = self.fr().eptr();
            if units > end.saturating_sub(eptr) {
                self.fm().set_eptr(end);
                self.scheck_partial()?;
            } else {
                self.fm().set_eptr(eptr + units);
            }
            return Ok(());
        }

        // `.` without UTF and without partial matching, in a loop of its
        // own. A newline stops it, and the full test of the newline then
        // notes its length, as in the loop below.
        if ctype == OP_ANY && !utf && self.mb.partial == 0 {
            let newline = self.mb.newline;
            let subject = &self.subject[..end];
            let mut eptr = self.fr().eptr();
            let stop = end.min(eptr.saturating_add(count as usize));
            while eptr < stop && newline.at(subject, eptr, false).is_none() {
                eptr += 1;
            }
            if eptr < stop {
                self.is_newline(eptr);
            }
            self.fm().set_eptr(eptr);
            return Ok(());
        }

        // `\d`, `\s`, `\w` and their negations without UTF, in a loop of
        // their own over the subject with the table of types read once. A
        // code unit above 255 has none of the types.
        if !utf && (OP_NOT_DIGIT..=OP_WORDCHAR).contains(&ctype) {
            let bit = type_bit(ctype);
            let negated = matches!(ctype, OP_NOT_DIGIT | OP_NOT_WHITESPACE | OP_NOT_WORDCHAR);
            let types = &self.re.tables[CTYPES_OFFSET..CTYPES_OFFSET + 256];
            let start = self.fr().eptr();
            let limit = count as usize;
            let room = (end - start).min(limit);
            let run = self.subject[start..start + room]
                .iter()
                .position(|unit| {
                    let has = usize::try_from(unit.to_u32())
                        .ok()
                        .and_then(|c| types.get(c))
                        .is_some_and(|&t| t & bit != 0);
                    has == negated
                })
                .unwrap_or(room);
            self.fm().set_eptr(start + run);
            if run == room && start + room >= end && room < limit {
                self.scheck_partial()?;
            }
            return Ok(());
        }

        // The position lives in a local, and the frame gets it before each
        // test that reads it there and at the end.
        let mut eptr = self.fr().eptr();
        for _ in 0..count {
            if eptr >= end {
                self.fm().set_eptr(eptr);
                self.scheck_partial()?;
                break;
            }
            match ctype {
                // `OP_ALLANY` comes here in UTF mode with a limit only.
                OP_ANY | OP_ALLANY => {
                    if ctype == OP_ANY {
                        if self.is_newline(eptr) {
                            break;
                        }
                        self.fm().set_eptr(eptr);
                        self.partial_crlf(eptr)?;
                    }
                    eptr = self.after_any(eptr);
                }
                OP_ANYNL => {
                    let (fc, length) = get_char_len(self.subject, eptr, utf);
                    if fc == 0x0d {
                        // A CR at the end is taken without a check for a
                        // partial match, as in the original.
                        let cr = eptr;
                        eptr += 1;
                        if cr + 1 >= end {
                            break;
                        }
                        if self.subject[cr + 1].to_u32() == 0x0a {
                            eptr += 1;
                        }
                    } else {
                        if !self.is_anynl(fc) {
                            break;
                        }
                        eptr += length;
                    }
                }
                _ => {
                    let (fc, length) = get_char_len(self.subject, eptr, utf);
                    if !self.has_type(ctype, fc).ok_or(PCRE2_ERROR_INTERNAL)? {
                        break;
                    }
                    eptr += length;
                }
            }
        }
        self.fm().set_eptr(eptr);
        Ok(())
    }

    /// The backing off of a maximizing repeat of a type or of a property.
    /// The last try goes on in this frame. After `\C` in UTF mode the start
    /// of the run may be inside a character, so a position before it ends
    /// the run too.
    pub(super) fn type_back(&mut self) -> Outcome {
        if self.fr().eptr() <= self.fr().type_repeat().start_eptr() {
            return Ok(Step::Next);
        }
        if !self.peekable(self.fr().ecode()) {
            let rm = match self.fr().type_repeat().ctype() as u8 {
                OP_PROP | OP_NOTPROP => RM221,
                _ if self.utf => RM220,
                _ => RM34,
            };
            return Ok(self.try_rest(rm));
        }
        self.type_back_loop()
    }

    /// The backing off before a simple opcode. A try that fails in the
    /// simple opcodes after the repeat is counted as a frame that is not
    /// made.
    #[inline(never)]
    fn type_back_loop(&mut self) -> Outcome {
        let hot = self.hot();
        loop {
            if self.fr().eptr() <= self.fr().type_repeat().start_eptr() {
                return Ok(Step::Next);
            }
            if let Some(start) = self.rest_start(&hot)? {
                let rm = match self.fr().type_repeat().ctype() as u8 {
                    OP_PROP | OP_NOTPROP => RM221,
                    _ if self.utf => RM220,
                    _ => RM34,
                };
                return Ok(self.rmatch_at(start, rm, 0));
            }
            // A try that fails at once backs off as its resume does.
            self.type_back_off();
        }
    }

    /// Gives one character of a maximizing repeat back. `\\R` backs off
    /// over a CRLF as a whole.
    #[inline(always)]
    fn type_back_off(&mut self) {
        let mut eptr = self.fr().eptr() - 1;
        if self.utf {
            eptr = back_char(self.subject, eptr);
        }
        if self.fr().type_repeat().ctype() as u8 == OP_ANYNL
            && eptr > self.fr().type_repeat().start_eptr()
            && self.subject[eptr].to_u32() == 0x0a
            && self.subject[eptr - 1].to_u32() == 0x0d
        {
            eptr -= 1;
        }
        self.fm().set_eptr(eptr);
    }

    /// `RM34`, `RM220` and `RM221`, after a try of a maximizing repeat of a
    /// type or of a property. `\R` backs off over a CRLF as a whole.
    pub(super) fn type_max_resume(&mut self, rrc: i32) -> Outcome {
        if rrc != MATCH_NOMATCH {
            return Ok(Step::Return(rrc));
        }
        self.type_back_off();
        self.type_back()
    }
}
