//! The code generator. After `compile_branch()` and `compile_regex()` in
//! pcre2_compile.c.
//!
//! The generator runs twice over the parsed pattern. The first run finds
//! the length of the code. It writes each item into a workspace and
//! forgets it once its length is counted. The second run writes the code
//! into a block of that length.
//!
//! The generator is ported in parts. An item that is absent so far ends it
//! with `ERROR_NOT_IMPLEMENTED`.

// The escapes have the names of the original, in which the case of the last
// letter is the case of the escape.
#![allow(non_upper_case_globals)]

use super::errors::*;
use super::escape::{ESC_b, ESC_p, ESC_A, ESC_B, ESC_C, ESC_K, ESC_P, ESC_Z};
use super::meta::*;
use super::CompileBlock;
use crate::config::LINK_SIZE;
use crate::consts::*;
use crate::internal::{
    ucd_any_i, ucd_caseset, ucd_dotted_i, ERROR_NOT_IMPLEMENTED, IMM2_SIZE, OP_ALLANY, OP_ALT,
    OP_ANY, OP_ASSERTBACK, OP_ASSERTBACK_NA, OP_ASSERTBACK_NOT, OP_CHAR, OP_CHARI, OP_CIRC,
    OP_CIRCM, OP_CLASS, OP_DOLL, OP_DOLLM, OP_KET, OP_NOTPROP, OP_NOT_UCP_WORD_BOUNDARY, OP_PROP,
    OP_REVERSE, OP_UCP_WORD_BOUNDARY, OP_VREVERSE, PCRE2_HASBKC, PCRE2_HASBSK, PCRE2_HASCRORLF,
    PT_ANY, PT_CLIST, PT_LAMP, PT_PC, UCD_CASELESS_SETS, UCD_TURKISH_DOTTED_I_CASESET, UCP_LL,
    UCP_LT, UCP_LU,
};
use crate::utf::ord2utf;

/// No code unit was found yet.
pub(super) const REQ_UNSET: u32 = 0xffff_ffff;
/// What was found is no fixed code unit.
pub(super) const REQ_NONE: u32 = 0xffff_fffe;
/// The code unit is matched caselessly.
pub(super) const REQ_CASELESS: u32 = 0x0000_0001;
/// An item of variable length follows the code unit.
pub(super) const REQ_VARY: u32 = 0x0000_0002;

/// The size of the workspace of the first run, in code units.
pub(super) const COMPILE_WORK_SIZE: usize = 3000 * LINK_SIZE;
/// An item must start this far before the end of the workspace.
const WORK_SIZE_SAFETY_MARGIN: usize = 100;
/// The limit of the length counter. It leaves room for the code of the end
/// of a group, so that not every addition needs a check.
const OFLOW_MAX: usize = i32::MAX as usize - 20;
/// The greatest length of the code, which a link of `LINK_SIZE` bytes can
/// span.
pub(super) const MAX_PATTERN_SIZE: usize = 1 << 16;

/// The first code unit of every match and a code unit that every match
/// has, as far as they are known, each with its flags. A flag value from
/// `REQ_NONE` on means that there is no such code unit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CodeUnits {
    pub firstcu: u32,
    pub firstcuflags: u32,
    pub reqcu: u32,
    pub reqcuflags: u32,
}

impl CodeUnits {
    const UNSET: CodeUnits = CodeUnits {
        firstcu: 0,
        firstcuflags: REQ_UNSET,
        reqcu: 0,
        reqcuflags: REQ_UNSET,
    };
}

/// The state of `compile_branch()` that its parts share.
struct Branch {
    options: u32,
    xoptions: u32,
    /// The index in the code at which the next item goes.
    code: usize,
    /// The index in the parsed pattern.
    pptr: usize,
    /// The code units of the branch so far.
    cu: CodeUnits,
    /// The code units to go back to when the item before is repeated zero
    /// times.
    zero: CodeUnits,
    /// `REQ_CASELESS` when matching is caseless.
    req_caseopt: u32,
    /// The item matches at least one character.
    matched_char: bool,
    /// Caseless matching is on for one character only.
    reset_caseful: bool,
}

pub(super) struct Generator<'a, 'b> {
    pub cb: &'b mut CompileBlock<'a>,
    /// The code. In the first run it is the workspace.
    pub code: Vec<u8>,
    /// The first run, which finds the length of the code.
    pub lengthrun: bool,
}

/// Whether a code of a parsed pattern is a quantifier.
fn is_quantifier(meta: u32) -> bool {
    (META_ASTERISK..=META_MINMAX_QUERY).contains(&meta)
}

impl Generator<'_, '_> {
    /// The element of the parsed pattern at an index. Past the end it is
    /// the code that ends a parsed pattern.
    fn at(&self, index: usize) -> u32 {
        self.cb
            .parsed_pattern
            .get(index)
            .copied()
            .unwrap_or(META_END)
    }

    /// Writes a code unit. The code grows when the index is past its end.
    /// The first run keeps inside its workspace by checks between the
    /// items, and the second run checks the length at the end.
    pub(super) fn put(&mut self, index: usize, value: u8) {
        if index >= self.code.len() {
            self.code.resize(index + 1, 0);
        }
        self.code[index] = value;
    }

    /// Reads a code unit. Past the end it is zero.
    pub(super) fn get(&self, index: usize) -> u8 {
        self.code.get(index).copied().unwrap_or(0)
    }

    /// Writes a value of two code units, the high part first. `PUT2` of
    /// the original, and `PUT` as well, because a link has two code units.
    pub(super) fn put2(&mut self, index: usize, value: u32) {
        self.put(index, (value >> 8) as u8);
        self.put(index + 1, value as u8);
    }

    /// Reads a value of two code units.
    pub(super) fn get2(&self, index: usize) -> u32 {
        (u32::from(self.get(index)) << 8) | u32::from(self.get(index + 1))
    }

    /// Compiles a group of branches, `compile_regex()` of the original.
    ///
    /// `codeptr` is the index of the opcode that starts the group, which
    /// is in place already. `pptrptr` is the index after the start of the
    /// group in the parsed pattern. Both are left after the group, the
    /// second one at its closing or at the end of the pattern. `skipunits`
    /// is the count of code units that follow the link of the start.
    ///
    /// In the first run the length of the group is added to `lengthptr`.
    /// Returns whether the group must match at least one character, and
    /// its code units.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compile_regex(
        &mut self,
        mut options: u32,
        mut xoptions: u32,
        codeptr: &mut usize,
        pptrptr: &mut usize,
        skipunits: usize,
        lengthptr: &mut usize,
    ) -> Result<(bool, CodeUnits), i32> {
        let start_bracket = *codeptr;
        let mut code = start_bracket;
        let mut last_branch = code;
        let mut pptr = *pptrptr;
        let mut nonempty = true;
        let mut cu = CodeUnits::UNSET;

        // The length of the start and the end of the group. It is counted
        // apart, because the items are not kept in the first run.
        let mut length = 2 + 2 * LINK_SIZE + skipunits;

        // A lookbehind has the lengths of its first branch at its start.
        let opcode = self.get(code);
        let lookbehind =
            opcode == OP_ASSERTBACK || opcode == OP_ASSERTBACK_NOT || opcode == OP_ASSERTBACK_NA;
        let mut lookbehindlength = 0;
        let mut lookbehindminlength = 0;
        if lookbehind {
            lookbehindlength = meta_data(self.at(pptr.wrapping_sub(1)));
            lookbehindminlength = self.at(pptr);
            pptr += SIZEOFFSET;
        }

        // A link of zero marks the group as still open.
        self.put2(code + 1, 0);
        code += 1 + LINK_SIZE + skipunits;

        loop {
            // A lookbehind steps back first. When all its branches have a
            // fixed length, or this one has, the step has one length.
            if lookbehind && lookbehindlength > 0 {
                if lookbehindminlength == super::lookbehind::LOOKBEHIND_MAX as u32
                    || lookbehindminlength == lookbehindlength
                {
                    self.put(code, OP_REVERSE);
                    self.put2(code + 1, lookbehindlength);
                    code += 1 + IMM2_SIZE;
                    length += 1 + IMM2_SIZE;
                } else {
                    self.put(code, OP_VREVERSE);
                    self.put2(code + 1, lookbehindminlength);
                    self.put2(code + 1 + IMM2_SIZE, lookbehindlength);
                    code += 1 + 2 * IMM2_SIZE;
                    length += 1 + 2 * IMM2_SIZE;
                }
            }

            let (branch_nonempty, branch) = self.compile_branch(
                &mut options,
                &mut xoptions,
                &mut code,
                &mut pptr,
                &mut length,
            )?;

            // If a branch can match an empty string, so can the group.
            if !branch_nonempty {
                nonempty = false;
            }

            if !self.lengthrun {
                if self.get(last_branch) != OP_ALT {
                    // The first branch gives the code units of the group.
                    cu = branch;
                } else {
                    // A later branch must agree with the ones before it.
                    let mut branch = branch;

                    // A first code unit that differs is dropped. It becomes
                    // the required one when there was none.
                    if cu.firstcuflags != branch.firstcuflags || cu.firstcu != branch.firstcu {
                        if cu.firstcuflags < REQ_NONE && cu.reqcuflags >= REQ_NONE {
                            cu.reqcu = cu.firstcu;
                            cu.reqcuflags = cu.firstcuflags;
                        }
                        cu.firstcuflags = REQ_NONE;
                    }

                    // Without a first code unit of the group, the one of
                    // the branch becomes its required one when it has none.
                    if cu.firstcuflags >= REQ_NONE
                        && branch.firstcuflags < REQ_NONE
                        && branch.reqcuflags >= REQ_NONE
                    {
                        branch.reqcu = branch.firstcu;
                        branch.reqcuflags = branch.firstcuflags;
                    }

                    // The required code units must be the same.
                    if (cu.reqcuflags & !REQ_VARY) != (branch.reqcuflags & !REQ_VARY)
                        || cu.reqcu != branch.reqcu
                    {
                        cu.reqcuflags = REQ_NONE;
                    } else {
                        cu.reqcu = branch.reqcu;
                        cu.reqcuflags |= branch.reqcuflags;
                    }
                }
            }

            // The end of the group or of the pattern.
            if meta_code(self.at(pptr)) != META_ALT {
                // The links of the branches point backwards while the group
                // is open. Now each one gets the distance to the next
                // branch, and the start gets the distance to the first
                // alternative or to the end.
                if !self.lengthrun {
                    let mut branch_length = (code - last_branch) as u32;
                    loop {
                        let prev_length = self.get2(last_branch + 1);
                        self.put2(last_branch + 1, branch_length);
                        branch_length = prev_length;
                        last_branch = last_branch.saturating_sub(branch_length as usize);
                        if branch_length == 0 {
                            break;
                        }
                    }
                }

                // The closing has the length of the whole group.
                self.put(code, OP_KET);
                self.put2(code + 1, (code - start_bracket) as u32);
                code += 1 + LINK_SIZE;

                *codeptr = code;
                *pptrptr = pptr;
                if self.lengthrun {
                    if *lengthptr > MAX_PATTERN_SIZE || MAX_PATTERN_SIZE - *lengthptr < length {
                        return Err(ERR20);
                    }
                    *lengthptr += length;
                }
                return Ok((nonempty, cu));
            }

            // Another branch follows.
            if self.lengthrun {
                // Each branch is compiled as if it were the only one.
                code = start_bracket + 1 + LINK_SIZE + skipunits;
                length += 1 + LINK_SIZE;
                if *lengthptr > MAX_PATTERN_SIZE || MAX_PATTERN_SIZE - *lengthptr < length {
                    self.cb.erroroffset = 0;
                    return Err(ERR20);
                }
                *lengthptr += length;
                length = 0;
            } else {
                // The link points back to the branch before.
                self.put(code, OP_ALT);
                self.put2(code + 1, (code - last_branch) as u32);
                last_branch = code;
                code += 1 + LINK_SIZE;
            }

            // The length of the next branch of a lookbehind.
            lookbehindlength = meta_data(self.at(pptr));
            pptr += 1;
        }
    }

    /// Compiles one branch, `compile_branch()` of the original.
    ///
    /// `codeptr` and `pptrptr` are the places in the code and in the
    /// parsed pattern, which are left at the end of the branch. Options
    /// that an item of the branch changes are given back, because they
    /// stay for the following branches.
    ///
    /// In the first run the length of the items is added to `lengthptr`.
    /// Returns whether the branch must match at least one character, and
    /// its code units.
    fn compile_branch(
        &mut self,
        optionsptr: &mut u32,
        xoptionsptr: &mut u32,
        codeptr: &mut usize,
        pptrptr: &mut usize,
        lengthptr: &mut usize,
    ) -> Result<(bool, CodeUnits), i32> {
        let orig_code = *codeptr;
        let mut last_code = orig_code;
        let mut nonempty = false;
        let mut b = Branch {
            options: *optionsptr,
            xoptions: *xoptionsptr,
            code: orig_code,
            pptr: *pptrptr,
            cu: CodeUnits::UNSET,
            zero: CodeUnits::UNSET,
            req_caseopt: 0,
            matched_char: false,
            reset_caseful: false,
        };

        // UTF and UCP cannot change inside a pattern.
        let utf = b.options & PCRE2_UTF != 0;
        let ucp = b.options & PCRE2_UCP != 0;

        // The mark for a code unit that is matched caselessly.
        if b.options & PCRE2_CASELESS != 0 {
            b.req_caseopt = REQ_CASELESS;
        }

        loop {
            let item = self.at(b.pptr);
            let meta = meta_code(item);
            let meta_arg = meta_data(item);

            // In the first run the length of the item before is counted
            // here, unless a quantifier follows it.
            if self.lengthrun {
                if b.code >= COMPILE_WORK_SIZE {
                    self.cb.erroroffset = 0;
                    return Err(ERR52);
                }
                if b.code > COMPILE_WORK_SIZE - WORK_SIZE_SAFETY_MARGIN {
                    self.cb.erroroffset = 0;
                    return Err(ERR86);
                }

                // A quantifier of zero can take an item away again. The
                // room for it was needed all the same, so the length never
                // goes down.
                if b.code < last_code {
                    b.code = last_code;
                }

                if !is_quantifier(meta) {
                    let used = b.code - orig_code;
                    if *lengthptr > OFLOW_MAX || OFLOW_MAX - *lengthptr < used {
                        self.cb.erroroffset = 0;
                        return Err(ERR20);
                    }
                    *lengthptr += used;
                    if *lengthptr > MAX_PATTERN_SIZE {
                        self.cb.erroroffset = 0;
                        return Err(ERR20);
                    }
                    b.code = orig_code;
                }
                last_code = b.code;
            }

            // An item that is no quantifier may be repeated by the next
            // one.
            if !is_quantifier(meta) && b.matched_char {
                nonempty = true;
            }
            b.matched_char = false;

            match meta {
                // The branch ends at the end of the pattern, at | or at ).
                META_END | META_ALT | META_KET => {
                    *optionsptr = b.options;
                    *xoptionsptr = b.xoptions;
                    *codeptr = b.code;
                    *pptrptr = b.pptr;
                    return Ok((nonempty, b.cu));
                }

                // In multiline mode a circumflex stops a following
                // character from being the first code unit.
                META_CIRCUMFLEX => {
                    if b.options & PCRE2_MULTILINE != 0 {
                        if b.cu.firstcuflags == REQ_UNSET {
                            b.cu.firstcuflags = REQ_NONE;
                            b.zero.firstcuflags = REQ_NONE;
                        }
                        self.emit(&mut b, OP_CIRCM);
                    } else {
                        self.emit(&mut b, OP_CIRC);
                    }
                }

                META_DOLLAR => {
                    let op = if b.options & PCRE2_MULTILINE != 0 {
                        OP_DOLLM
                    } else {
                        OP_DOLL
                    };
                    self.emit(&mut b, op);
                }

                // After a dot at the start there is no first code unit,
                // whatever repeat follows. The required one stays.
                META_DOT => {
                    b.matched_char = true;
                    if b.cu.firstcuflags == REQ_UNSET {
                        b.cu.firstcuflags = REQ_NONE;
                    }
                    b.zero = b.cu;
                    let op = if b.options & PCRE2_DOTALL != 0 {
                        OP_ALLANY
                    } else {
                        OP_ANY
                    };
                    self.emit(&mut b, op);
                }

                // An empty class matches nothing, and it has no opcode of
                // its own. The negated empty class matches any character.
                META_CLASS_EMPTY | META_CLASS_EMPTY_NOT => {
                    b.matched_char = true;
                    if meta == META_CLASS_EMPTY_NOT {
                        self.emit(&mut b, OP_ALLANY);
                    } else {
                        self.emit_empty_class(&mut b);
                    }
                    if b.cu.firstcuflags == REQ_UNSET {
                        b.cu.firstcuflags = REQ_NONE;
                    }
                    b.zero.firstcu = b.cu.firstcu;
                    b.zero.firstcuflags = b.cu.firstcuflags;
                }

                // A change of options, which stays for the rest of the
                // group.
                META_OPTIONS => {
                    b.options = self.at(b.pptr + 1);
                    b.xoptions = self.at(b.pptr + 2);
                    b.pptr += 2;
                    b.req_caseopt = if b.options & PCRE2_CASELESS != 0 {
                        REQ_CASELESS
                    } else {
                        0
                    };
                }

                META_ESCAPE => self.escape(&mut b, meta_arg as i32, utf)?,

                // A literal that is as big as the codes of a parsed
                // pattern.
                META_BIGVALUE => {
                    b.pptr += 1;
                    let c = self.at(b.pptr);
                    self.normal_char(&mut b, c, utf, ucp);
                }

                // The other items are absent so far.
                _ if meta >= META_END => return Err(ERROR_NOT_IMPLEMENTED),

                // A literal character.
                _ => self.normal_char(&mut b, item, utf, ucp),
            }

            b.pptr += 1;
        }
    }

    /// Adds a code unit to the code of a branch.
    fn emit(&mut self, b: &mut Branch, value: u8) {
        self.put(b.code, value);
        b.code += 1;
    }

    /// Adds a class that matches nothing.
    fn emit_empty_class(&mut self, b: &mut Branch) {
        self.emit(b, OP_CLASS);
        for _ in 0..32 {
            self.emit(b, 0);
        }
    }

    /// Handles an escape that is left in the parsed pattern, such as `\d`,
    /// `\b` or `\p`. For most of them the opcode has the value of the
    /// escape.
    fn escape(&mut self, b: &mut Branch, mut escape: i32, utf: bool) -> Result<(), i32> {
        // The escapes that take a character lie between \b and \Z. After
        // one of them at the start there is no first code unit.
        if escape > ESC_b && escape < ESC_Z {
            b.matched_char = true;
            if b.cu.firstcuflags == REQ_UNSET {
                b.cu.firstcuflags = REQ_NONE;
            }
        }

        // What a repeat of zero goes back to.
        b.zero = b.cu;

        if escape == ESC_P || escape == ESC_p {
            b.pptr += 1;
            let data = self.at(b.pptr);
            let mut ptype = data >> 16;
            let mut pdata = data & 0xffff;

            // In caseless matching the upper, lower and title case letters
            // are all the same.
            if b.options & PCRE2_CASELESS != 0
                && ptype == u32::from(PT_PC)
                && [UCP_LU, UCP_LL, UCP_LT].map(u32::from).contains(&pdata)
            {
                ptype = u32::from(PT_LAMP);
                pdata = 0;
            }

            // \p{Any} is compiled like a dot that matches all, and \P{Any}
            // like an empty class, for the benefit of the anchoring code.
            if ptype == u32::from(PT_ANY) {
                if escape == ESC_P {
                    self.emit_empty_class(b);
                } else {
                    self.emit(b, OP_ALLANY);
                }
            } else {
                self.emit(b, if escape == ESC_p { OP_PROP } else { OP_NOTPROP });
                self.emit(b, ptype as u8);
                self.emit(b, pdata as u8);
            }
            return Ok(());
        }

        // \K is not allowed in a lookaround, as in Perl, unless an option
        // asks for it.
        if self.cb.assert_depth > 0
            && escape == ESC_K
            && b.xoptions & PCRE2_EXTRA_ALLOW_LOOKAROUND_BSK == 0
        {
            return Err(ERR99);
        }

        match escape {
            // Without UTF \C is a dot that matches all, so that it works in
            // lookbehinds and with the other matching function.
            ESC_C => {
                self.cb.external_flags |= PCRE2_HASBKC;
                if !utf {
                    escape = i32::from(OP_ALLANY);
                }
            }

            // \b and \B look at the character before, and \A behaves as if
            // it did. With UCP the boundaries have opcodes of their own,
            // unless words are kept to ASCII.
            ESC_B | ESC_b | ESC_A => {
                if escape != ESC_A
                    && b.options & PCRE2_UCP != 0
                    && b.xoptions & PCRE2_EXTRA_ASCII_BSW == 0
                {
                    escape = i32::from(if escape == ESC_B {
                        OP_NOT_UCP_WORD_BOUNDARY
                    } else {
                        OP_UCP_WORD_BOUNDARY
                    });
                }
                if self.cb.max_lookbehind == 0 {
                    self.cb.max_lookbehind = 1;
                }
            }

            ESC_K => self.cb.external_flags |= PCRE2_HASBSK,

            _ => {}
        }

        self.emit(b, escape as u8);
        Ok(())
    }

    /// Handles a literal character, `NORMAL_CHAR_SET` of the original.
    fn normal_char(&mut self, b: &mut Branch, c: u32, utf: bool, ucp: bool) {
        b.matched_char = true;

        // In caseless UTF or UCP mode a character with more than one other
        // case is matched by the set of its cases. A restriction of
        // caseless matching ignores a set that starts with an ASCII
        // character. The Turkish rules have fixed sets for the letter i.
        if (utf || ucp) && b.options & PCRE2_CASELESS != 0 {
            let turkish = PCRE2_EXTRA_TURKISH_CASING;
            let restrict = PCRE2_EXTRA_CASELESS_RESTRICT;
            let mut caseset;
            if b.xoptions & (turkish | restrict) == turkish && ucd_any_i(c) {
                caseset = UCD_TURKISH_DOTTED_I_CASESET + if ucd_dotted_i(c) { 0 } else { 3 };
            } else {
                caseset = u32::from(ucd_caseset(c));
                if caseset != 0
                    && b.xoptions & restrict != 0
                    && UCD_CASELESS_SETS
                        .get(caseset as usize)
                        .is_some_and(|&first| first < 128)
                {
                    caseset = 0;
                }
            }

            if caseset != 0 {
                self.emit(b, OP_PROP);
                self.emit(b, PT_CLIST);
                self.emit(b, caseset as u8);
                if b.cu.firstcuflags == REQ_UNSET {
                    b.cu.firstcuflags = REQ_NONE;
                    b.zero.firstcuflags = REQ_NONE;
                }
                return;
            }
        }

        self.single_char(b, c, utf);
    }

    /// Adds a character that is matched casefully, or caselessly with one
    /// other case at most. `CLASS_CASELESS_CHAR` of the original.
    fn single_char(&mut self, b: &mut Branch, c: u32, utf: bool) {
        // The code units of the character.
        let mut mcbuffer = [0u8; 6];
        let mclength = if utf {
            ord2utf(c, &mut mcbuffer)
        } else {
            mcbuffer[0] = c as u8;
            1
        };

        let op = if b.options & PCRE2_CASELESS != 0 {
            OP_CHARI
        } else {
            OP_CHAR
        };
        self.emit(b, op);
        for &unit in &mcbuffer[..mclength] {
            self.emit(b, unit);
        }
        let last = u32::from(mcbuffer[mclength - 1]);

        // Remember that \r or \n was seen.
        if mcbuffer[0] == b'\r' || mcbuffer[0] == b'\n' {
            self.cb.external_flags |= PCRE2_HASCRORLF;
        }

        if b.cu.firstcuflags == REQ_UNSET {
            // This character gives the first code unit. A repeat of zero
            // takes it away again.
            b.zero.firstcuflags = REQ_NONE;
            b.zero.reqcu = b.cu.reqcu;
            b.zero.reqcuflags = b.cu.reqcuflags;

            // A character of more than one code unit gives a first code
            // unit only when it is matched casefully.
            if mclength == 1 || b.req_caseopt == 0 {
                b.cu.firstcu = u32::from(mcbuffer[0]);
                b.cu.firstcuflags = b.req_caseopt;
                if mclength != 1 {
                    b.cu.reqcu = last;
                    b.cu.reqcuflags = self.cb.req_varyopt;
                }
            } else {
                b.cu.firstcuflags = REQ_NONE;
                b.cu.reqcuflags = REQ_NONE;
            }
        } else {
            // There is a first code unit already. This character gives the
            // required one when it has one code unit or is matched
            // casefully.
            b.zero = b.cu;
            if mclength == 1 || b.req_caseopt == 0 {
                b.cu.reqcu = last;
                b.cu.reqcuflags = b.req_caseopt | self.cb.req_varyopt;
            }
        }

        // Caseless matching that was on for this character only.
        if b.reset_caseful {
            b.options &= !PCRE2_CASELESS;
            b.req_caseopt = 0;
            b.reset_caseful = false;
        }
    }
}
