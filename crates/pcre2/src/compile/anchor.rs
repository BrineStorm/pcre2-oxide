//! The passes over the compiled code that find whether a pattern is
//! anchored, whether every match starts a line and which code unit an
//! assertion at the start requires. After `first_significant_code()`,
//! `is_anchored()`, `is_startline()` and `find_firstassertedcu()` in
//! pcre2_compile.c.
//!
//! The functions of the original call themselves for each group inside
//! another. Here the groups that wait to be looked at are kept in a list on
//! the heap, so that the depth of a pattern takes no stack. A group that
//! cannot be listed for lack of memory counts as not anchored, which only
//! leaves out an optimization.

use super::generate::{REQ_CASELESS, REQ_NONE};
use crate::code_unit::CodeUnit;
use crate::internal::*;
use crate::reader;

/// What the passes need from the compiled pattern besides its code.
pub(super) struct AnchorInfo<'c, U: CodeUnit = u8> {
    pub code: &'c [U],
    /// A bit for each group below 32 that a back reference refers to. The
    /// lowest bit stands for the higher groups.
    pub backref_map: u32,
    /// The pattern has (*PRUNE) or (*SKIP), which break the anchoring by
    /// `.*`.
    pub had_pruneorskip: bool,
    /// The anchoring by a leading `.*` is enabled.
    pub dotstar_anchor: bool,
}

impl<U: CodeUnit> AnchorInfo<'_, U> {
    fn op(&self, at: usize) -> u8 {
        reader::op(self.code, at)
    }

    fn link(&self, at: usize) -> usize {
        reader::link(self.code, at)
    }

    fn imm2(&self, at: usize) -> u32 {
        reader::imm2(self.code, at)
    }

    /// The closing of the group at `at`. Damaged code goes to the end.
    fn group_end(&self, at: usize) -> usize {
        reader::group_end(self.code, at).unwrap_or(self.code.len())
    }

    /// The length of an opcode from the table.
    fn length(&self, at: usize) -> usize {
        U::OP_LENGTHS[usize::from(self.op(at))]
    }

    /// Skips the items at the start of a group that do not decide where a
    /// match starts, `first_significant_code()`. With `skipassert` the
    /// negative and the backward assertions and the word boundaries are
    /// skipped as well.
    pub fn first_significant_code(&self, mut at: usize, skipassert: bool) -> usize {
        loop {
            match self.op(at) {
                OP_ASSERT_NOT | OP_ASSERTBACK | OP_ASSERTBACK_NOT | OP_ASSERTBACK_NA => {
                    if !skipassert {
                        return at;
                    }
                    at = self.group_end(at);
                    at += self.length(at);
                }
                OP_WORD_BOUNDARY
                | OP_NOT_WORD_BOUNDARY
                | OP_UCP_WORD_BOUNDARY
                | OP_NOT_UCP_WORD_BOUNDARY => {
                    if !skipassert {
                        return at;
                    }
                    at += self.length(at);
                }
                OP_CALLOUT | OP_CREF | OP_DNCREF | OP_RREF | OP_DNRREF | OP_FALSE | OP_TRUE => {
                    at += self.length(at);
                }
                OP_CALLOUT_STR => at += self.link(at + 1 + 2 * U::LINK_SIZE),
                OP_SKIPZERO => at += 2 + self.link(at + 2) + U::LINK_SIZE,
                OP_COND | OP_SCOND => {
                    // Only a DEFINE group of one branch is skipped.
                    let length = self.link(at + 1);
                    if self.op(at + 1 + U::LINK_SIZE) != OP_FALSE || self.op(at + length) != OP_KET
                    {
                        return at;
                    }
                    at += length + 1 + U::LINK_SIZE;
                }
                OP_MARK | OP_COMMIT_ARG | OP_PRUNE_ARG | OP_SKIP_ARG | OP_THEN_ARG => {
                    at += reader::unit(self.code, at + 1) as usize + self.length(at);
                }
                _ => return at,
            }
        }
    }

    /// The map of the groups that a group is inside, with this group.
    fn with_group(&self, at: usize, bracket_map: u32) -> u32 {
        let number = self.imm2(at + 1 + U::LINK_SIZE);
        bracket_map | if number < 32 { 1 << number } else { 1 }
    }

    /// Tells whether a leading `.*` may count as an anchor or a line start.
    fn dotstar_counts(&self, bracket_map: u32, atomcount: u32, inassert: bool) -> bool {
        bracket_map & self.backref_map == 0
            && atomcount == 0
            && !self.had_pruneorskip
            && !inassert
            && self.dotstar_anchor
    }

    /// Tells whether every branch of the group at `code` is anchored, by
    /// `^`, `\A`, `\G` or a leading `.*` in DOTALL mode, `is_anchored()`.
    /// The `.*` does not count inside a group that a back reference refers
    /// to, inside an atomic group or an assertion, or with (*PRUNE) or
    /// (*SKIP) in the pattern.
    ///
    /// The original combines the answers of the groups inside with "and",
    /// so the pattern is anchored when every group that the scan reaches
    /// is. They are looked at from a list in place of the calls.
    pub fn is_anchored(
        &self,
        code: usize,
        bracket_map: u32,
        atomcount: u32,
        inassert: bool,
    ) -> bool {
        let mut pending = Vec::new();
        let mut next = Some(Scope {
            code,
            bracket_map,
            atomcount,
            inassert,
        });
        while let Some(Scope {
            mut code,
            bracket_map,
            atomcount,
            inassert,
        }) = next.take().or_else(|| pending.pop())
        {
            loop {
                let scode = self.first_significant_code(code + self.length(code), false);
                let op = self.op(scode);
                let inside = |bracket_map, atomcount, inassert| Scope {
                    code: scode,
                    bracket_map,
                    atomcount,
                    inassert,
                };
                let group = match op {
                    OP_BRA | OP_BRAPOS | OP_SBRA | OP_SBRAPOS => {
                        Some(inside(bracket_map, atomcount, inassert))
                    }
                    OP_CBRA | OP_CBRAPOS | OP_SCBRA | OP_SCBRAPOS => Some(inside(
                        self.with_group(scode, bracket_map),
                        atomcount,
                        inassert,
                    )),
                    OP_ASSERT | OP_ASSERT_NA => Some(inside(bracket_map, atomcount, true)),
                    // A condition without a second branch cannot be anchored.
                    OP_COND | OP_SCOND => {
                        if self.op(scode + self.link(scode + 1)) != OP_ALT {
                            return false;
                        }
                        Some(inside(bracket_map, atomcount, inassert))
                    }
                    OP_ONCE => Some(inside(bracket_map, atomcount + 1, inassert)),
                    OP_TYPESTAR | OP_TYPEMINSTAR | OP_TYPEPOSSTAR => {
                        if self.op(scode + 1) != OP_ALLANY
                            || !self.dotstar_counts(bracket_map, atomcount, inassert)
                        {
                            return false;
                        }
                        None
                    }
                    _ if op == OP_SOD || op == OP_SOM || op == OP_CIRC => None,
                    _ => return false,
                };
                if let Some(group) = group {
                    if pending.try_reserve(1).is_err() {
                        return false;
                    }
                    pending.push(group);
                }
                code += self.link(code + 1);
                if self.op(code) != OP_ALT {
                    break;
                }
            }
        }
        true
    }

    /// Tells whether every branch of the group at `code` starts a line, by
    /// `^` or a leading `.*` without DOTALL, `is_startline()`. A condition
    /// counts when it is an assertion that starts a line and what follows
    /// it starts one too. As for `is_anchored()`, every group that the scan
    /// reaches must start a line, and they are looked at from a list.
    pub fn is_startline(
        &self,
        code: usize,
        bracket_map: u32,
        atomcount: u32,
        inassert: bool,
    ) -> bool {
        let mut pending: Vec<Scope> = Vec::new();
        let mut next = Some(Scope {
            code,
            bracket_map,
            atomcount,
            inassert,
        });
        while let Some(Scope {
            mut code,
            bracket_map,
            atomcount,
            inassert,
        }) = next.take().or_else(|| pending.pop())
        {
            loop {
                let mut scode = self.first_significant_code(code + self.length(code), false);
                let mut op = self.op(scode);

                if op == OP_COND {
                    scode += 1 + U::LINK_SIZE;
                    match self.op(scode) {
                        OP_CALLOUT => scode += U::OP_LENGTHS[usize::from(OP_CALLOUT)],
                        OP_CALLOUT_STR => scode += self.link(scode + 1 + 2 * U::LINK_SIZE),
                        _ => {}
                    }
                    match self.op(scode) {
                        OP_CREF | OP_DNCREF | OP_RREF | OP_DNRREF | OP_FAIL | OP_FALSE
                        | OP_TRUE => {
                            return false;
                        }
                        _ => {
                            // The condition must start a line as well.
                            if pending.try_reserve(1).is_err() {
                                return false;
                            }
                            pending.push(Scope {
                                code: scode,
                                bracket_map,
                                atomcount,
                                inassert: true,
                            });
                            scode = self.group_end(scode) + 1 + U::LINK_SIZE;
                        }
                    }
                    scode = self.first_significant_code(scode, false);
                    op = self.op(scode);
                }

                let inside = |bracket_map, atomcount, inassert| Scope {
                    code: scode,
                    bracket_map,
                    atomcount,
                    inassert,
                };
                let group = match op {
                    OP_BRA | OP_BRAPOS | OP_SBRA | OP_SBRAPOS => {
                        Some(inside(bracket_map, atomcount, inassert))
                    }
                    OP_CBRA | OP_CBRAPOS | OP_SCBRA | OP_SCBRAPOS => Some(inside(
                        self.with_group(scode, bracket_map),
                        atomcount,
                        inassert,
                    )),
                    OP_ASSERT | OP_ASSERT_NA => Some(inside(bracket_map, atomcount, true)),
                    OP_ONCE => Some(inside(bracket_map, atomcount + 1, inassert)),
                    OP_TYPESTAR | OP_TYPEMINSTAR | OP_TYPEPOSSTAR => {
                        if self.op(scode + 1) != OP_ANY
                            || !self.dotstar_counts(bracket_map, atomcount, inassert)
                        {
                            return false;
                        }
                        None
                    }
                    _ if op == OP_CIRC || op == OP_CIRCM => None,
                    _ => return false,
                };
                if let Some(group) = group {
                    if pending.try_reserve(1).is_err() {
                        return false;
                    }
                    pending.push(group);
                }
                code += self.link(code + 1);
                if self.op(code) != OP_ALT {
                    break;
                }
            }
        }
        true
    }

    /// The code unit that every branch of the group at `code` asserts at
    /// its start, with `REQ_CASELESS` or 0 as its flags, or `REQ_NONE`
    /// flags, `find_firstassertedcu()`. A code unit counts only inside a
    /// positive assertion. A caseless one must be a character of one code
    /// unit.
    ///
    /// A group inside gives its code unit to the branch it is in. The
    /// original calls itself for it. Here the groups whose branches are
    /// still to be looked at wait in a list, and the answer of a group goes
    /// to the one below it in the list. Without a code unit anywhere there
    /// is none for the whole pattern.
    pub fn find_firstassertedcu(&self, code: usize, inassert: u32) -> (u32, u32) {
        const NONE: (u32, u32) = (0, REQ_NONE);
        let mut waiting: Vec<Asserted> = Vec::new();
        let mut current = Asserted {
            code,
            inassert,
            c: 0,
            cflags: REQ_NONE,
        };
        // The answer of the group that has just been looked at, for the
        // branch of the one that waits for it.
        let mut answer: Option<(u32, u32)> = None;
        loop {
            if let Some((d, dflags)) = answer.take() {
                if dflags >= REQ_NONE {
                    return NONE;
                }
                if current.cflags >= REQ_NONE {
                    (current.c, current.cflags) = (d, dflags);
                } else if current.c != d || current.cflags != dflags {
                    return NONE;
                }
            } else {
                let op = self.op(current.code);
                let xl = if matches!(op, OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS) {
                    U::IMM2_SIZE
                } else {
                    0
                };
                let mut scode =
                    self.first_significant_code(current.code + 1 + U::LINK_SIZE + xl, true);
                let op = self.op(scode);
                match op {
                    OP_BRA | OP_BRAPOS | OP_CBRA | OP_SCBRA | OP_CBRAPOS | OP_SCBRAPOS
                    | OP_ASSERT | OP_ASSERT_NA | OP_ONCE | OP_SCRIPT_RUN => {
                        let deeper =
                            current.inassert + u32::from(op == OP_ASSERT || op == OP_ASSERT_NA);
                        if waiting.try_reserve(1).is_err() {
                            return NONE;
                        }
                        let inside = Asserted {
                            code: scode,
                            inassert: deeper,
                            c: 0,
                            cflags: REQ_NONE,
                        };
                        waiting.push(std::mem::replace(&mut current, inside));
                        continue;
                    }
                    OP_EXACT | OP_CHAR | OP_PLUS | OP_MINPLUS | OP_POSPLUS => {
                        if op == OP_EXACT {
                            scode += U::IMM2_SIZE;
                        }
                        if current.inassert == 0 {
                            return NONE;
                        }
                        let unit = reader::unit(self.code, scode + 1);
                        if current.cflags >= REQ_NONE {
                            (current.c, current.cflags) = (unit, 0);
                        } else if current.c != unit {
                            return NONE;
                        }
                    }
                    OP_EXACTI | OP_CHARI | OP_PLUSI | OP_MINPLUSI | OP_POSPLUSI => {
                        if op == OP_EXACTI {
                            scode += U::IMM2_SIZE;
                        }
                        if current.inassert == 0 {
                            return NONE;
                        }
                        // The first code unit of a character of several
                        // units cannot stand for it in either case.
                        let unit = reader::unit(self.code, scode + 1);
                        let several = match U::WIDTH {
                            8 => unit >= 0x80,
                            16 => (0xd800..=0xdfff).contains(&unit),
                            _ => false,
                        };
                        if several {
                            return NONE;
                        }
                        if current.cflags >= REQ_NONE {
                            (current.c, current.cflags) = (unit, REQ_CASELESS);
                        } else if current.c != unit {
                            return NONE;
                        }
                    }
                    _ => return NONE,
                }
            }

            // The branch is done. The next one follows, or the group gives
            // its answer to the one that waits for it.
            current.code += self.link(current.code + 1);
            if self.op(current.code) == OP_ALT {
                continue;
            }
            let result = (current.c, current.cflags);
            match waiting.pop() {
                Some(outer) => {
                    current = outer;
                    answer = Some(result);
                }
                None => return result,
            }
        }
    }
}

/// A group whose branches must all be anchored or start a line, with what
/// the groups around it say about a leading `.*`.
struct Scope {
    code: usize,
    bracket_map: u32,
    atomcount: u32,
    inassert: bool,
}

/// A group of `find_firstassertedcu()` with the code unit that its
/// branches so far assert.
struct Asserted {
    code: usize,
    inassert: u32,
    c: u32,
    cflags: u32,
}
