//! Tests of one code unit, of a newline and of the anchors.

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I64, I8};
use cranelift_codegen::ir::{Block, BlockArg, InstBuilder, MemFlagsData, Value};
use pcre2_oxide::raw::internal::{
    Item, CTYPES_OFFSET, FCC_OFFSET, LCC_OFFSET, OP_CIRC, OP_CIRCM, OP_DOLL, OP_DOLLM, OP_EOD,
    OP_EODN, OP_SOD, OP_SOM,
};
use pcre2_oxide::raw::{
    PCRE2_NEWLINE_ANY, PCRE2_NEWLINE_ANYCRLF, PCRE2_NEWLINE_CR, PCRE2_NEWLINE_CRLF,
    PCRE2_NEWLINE_LF, PCRE2_NEWLINE_NUL,
};

use super::Emitter;
use crate::call::{F_ALT_CIRCUMFLEX, F_DOLLAR_ENDONLY, F_NOTBOL, F_NOTEOL};

const CR: u8 = 0x0d;
const LF: u8 = 0x0a;

/// The newline of a pattern, which its code is made for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Newline {
    /// One fixed code unit.
    One(u8),
    /// Two fixed code units, CRLF.
    Two(u8, u8),
    /// CR, LF or CRLF.
    AnyCrlf,
    /// Any of the newlines of Unicode below 256, and CRLF.
    Any,
}

impl Newline {
    /// The newline of a convention of the pattern, `PCRE2_NEWLINE_`.
    pub(crate) fn of_convention(convention: u32) -> Option<Newline> {
        Some(match convention {
            PCRE2_NEWLINE_CR => Newline::One(CR),
            PCRE2_NEWLINE_LF => Newline::One(LF),
            PCRE2_NEWLINE_NUL => Newline::One(0),
            PCRE2_NEWLINE_CRLF => Newline::Two(CR, LF),
            PCRE2_NEWLINE_ANYCRLF => Newline::AnyCrlf,
            PCRE2_NEWLINE_ANY => Newline::Any,
            _ => return None,
        })
    }
}

impl Emitter<'_, '_> {
    /// The code unit at a position that is inside the subject.
    pub(super) fn unit(&mut self, at: Value) -> Value {
        self.check_inside(at, 1, self.e.true_end);
        let addr = self.b.ins().iadd(self.e.subject, at);
        self.b.ins().uload8(I64, MemFlagsData::trusted(), addr, 0)
    }

    /// A byte of the character tables for a code unit.
    pub(super) fn table(&mut self, offset: usize, unit: Value) -> Value {
        let addr = self.b.ins().iadd(self.e.tables, unit);
        self.b
            .ins()
            .uload8(I64, MemFlagsData::trusted(), addr, offset as i32)
    }

    /// A byte of the character tables at a fixed place.
    pub(super) fn table_at(&mut self, at: usize) -> Value {
        self.b
            .ins()
            .uload8(I64, MemFlagsData::trusted(), self.e.tables, at as i32)
    }

    /// Whether `unit` at `eptr` passes the test of an item alone.
    pub(super) fn test_one(&mut self, item: Item, unit: Value, eptr: Value) -> Option<Value> {
        Some(match item {
            Item::Char(c) => self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(c)),
            // Both sides go to lower case, pcre2_match.c, OP_CHARI.
            Item::CharI(c) => {
                let lower = self.table(LCC_OFFSET, unit);
                let wanted = self.table_at(LCC_OFFSET + usize::from(c));
                self.b.ins().icmp(IntCC::Equal, lower, wanted)
            }
            Item::Not(c) => self.b.ins().icmp_imm_u(IntCC::NotEqual, unit, i64::from(c)),
            Item::NotI(c) => {
                let other = self.table_at(FCC_OFFSET + usize::from(c));
                let not_c = self.b.ins().icmp_imm_u(IntCC::NotEqual, unit, i64::from(c));
                let not_other = self.b.ins().icmp(IntCC::NotEqual, unit, other);
                self.b.ins().band(not_c, not_other)
            }
            // The unit is in the subject, so a newline of one code unit or
            // one that starts with CR is there exactly when the unit is one.
            Item::Any => match self.newline {
                Newline::One(c) => self.b.ins().icmp_imm_u(IntCC::NotEqual, unit, i64::from(c)),
                Newline::AnyCrlf => {
                    let not_lf = self
                        .b
                        .ins()
                        .icmp_imm_u(IntCC::NotEqual, unit, i64::from(LF));
                    let not_cr = self
                        .b
                        .ins()
                        .icmp_imm_u(IntCC::NotEqual, unit, i64::from(CR));
                    self.b.ins().band(not_lf, not_cr)
                }
                // LF, VT, FF and CR, and NEL, which has one code unit
                // without UTF.
                Newline::Any => {
                    let from_lf = self.b.ins().iadd_imm_s(unit, -i64::from(LF));
                    let outside = self.b.ins().icmp_imm_u(
                        IntCC::UnsignedGreaterThan,
                        from_lf,
                        i64::from(CR - LF),
                    );
                    let not_nel = self.b.ins().icmp_imm_u(IntCC::NotEqual, unit, 0x85);
                    self.b.ins().band(outside, not_nel)
                }
                Newline::Two(..) => {
                    let length = self.newline_at(eptr);
                    self.b.ins().icmp_imm_u(IntCC::Equal, length, 0)
                }
            },
            Item::AllAny => self.b.ins().iconst(I8, 1),
            Item::Ctype(bit, want) => {
                let types = self.table(CTYPES_OFFSET, unit);
                let set = self.b.ins().band_imm_u(types, i64::from(bit));
                let cc = if want { IntCC::NotEqual } else { IntCC::Equal };
                self.b.ins().icmp_imm_u(cc, set, 0)
            }
            Item::Class(n) => {
                if usize::from(n) >= self.prog.classes().len() {
                    return None;
                }
                self.in_map(usize::from(n), unit)
            }
        })
    }

    /// Whether `unit` at `eptr` passes the test of an item in a repeat.
    /// A repeat of a caseless character takes the character and its other
    /// case, where a single one compares lower cases, pcre2_match.c,
    /// `OP_STARI`.
    pub(super) fn test_rep(&mut self, item: Item, unit: Value, eptr: Value) -> Option<Value> {
        let ok = match item {
            Item::CharI(c) => {
                let other = self.table_at(FCC_OFFSET + usize::from(c));
                let same = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(c));
                let is_other = self.b.ins().icmp(IntCC::Equal, unit, other);
                self.b.ins().bor(same, is_other)
            }
            _ => self.test_one(item, unit, eptr)?,
        };
        Some(ok)
    }

    /// Whether a code unit is in a bitmap of the `Ctx`.
    pub(super) fn in_map(&mut self, n: usize, unit: Value) -> Value {
        let byte = self.b.ins().ushr_imm_u(unit, 3);
        let addr = self.b.ins().iadd(self.e.classes, byte);
        let map = self
            .b
            .ins()
            .uload8(I64, MemFlagsData::trusted(), addr, 32 * n as i32);
        let bit = self.b.ins().band_imm_u(unit, 7);
        let map = self.b.ins().ushr(map, bit);
        let set = self.b.ins().band_imm_u(map, 1);
        self.b.ins().icmp_imm_u(IntCC::NotEqual, set, 0)
    }

    /// The length of the newline at `eptr`, or 0, `IS_NEWLINE`. The newline
    /// lies inside the subject up to its end.
    fn newline_at(&mut self, eptr: Value) -> Value {
        let done = self.b.create_block();
        self.b.append_block_param(done, I64);
        let [zero, one, two] = [0, 1, 2].map(|n| self.int(n));
        let ret = |v: Value| [BlockArg::Value(v)];
        let inside = self.b.create_block();
        let in_subject = self.b.ins().icmp(IntCC::UnsignedLessThan, eptr, self.e.len);
        self.b.ins().brif(in_subject, inside, &[], done, &ret(zero));
        self.b.switch_to_block(inside);
        let unit = self.unit(eptr);
        let after = self.b.ins().iadd_imm_s(eptr, 1);
        let room_for_two = self
            .b
            .ins()
            .icmp(IntCC::UnsignedLessThan, after, self.e.len);
        match self.newline {
            Newline::One(c) => {
                let is = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(c));
                let length = self.b.ins().select(is, one, zero);
                self.b.ins().jump(done, &ret(length));
            }
            Newline::Two(first, second) => {
                let is_first = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::Equal, unit, i64::from(first));
                let maybe = self.b.ins().band(is_first, room_for_two);
                let check = self.b.create_block();
                self.b.ins().brif(maybe, check, &[], done, &ret(zero));
                self.b.switch_to_block(check);
                let next = self.unit(after);
                let is = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::Equal, next, i64::from(second));
                let length = self.b.ins().select(is, two, zero);
                self.b.ins().jump(done, &ret(length));
            }
            Newline::AnyCrlf | Newline::Any => {
                let single = if self.newline == Newline::Any {
                    // LF, VT and FF, and NEL, which has one code unit
                    // without UTF.
                    let from_lf = self.b.ins().iadd_imm_s(unit, -i64::from(LF));
                    let lf_to_ff =
                        self.b
                            .ins()
                            .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, from_lf, 2);
                    let nel = self.b.ins().icmp_imm_u(IntCC::Equal, unit, 0x85);
                    self.b.ins().bor(lf_to_ff, nel)
                } else {
                    self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(LF))
                };
                let is_cr = self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(CR));
                let (cr, other) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(is_cr, cr, &[], other, &[]);
                self.b.switch_to_block(other);
                let length = self.b.ins().select(single, one, zero);
                self.b.ins().jump(done, &ret(length));
                self.b.switch_to_block(cr);
                let crlf = self.b.create_block();
                self.b.ins().brif(room_for_two, crlf, &[], done, &ret(one));
                self.b.switch_to_block(crlf);
                let next = self.unit(after);
                let is_lf = self.b.ins().icmp_imm_u(IntCC::Equal, next, i64::from(LF));
                let length = self.b.ins().select(is_lf, two, one);
                self.b.ins().jump(done, &ret(length));
            }
        }
        self.b.switch_to_block(done);
        self.b.block_params(done)[0]
    }

    /// Whether a newline ends at `eptr`, which is after the start of the
    /// subject, `WAS_NEWLINE`.
    fn newline_before(&mut self, eptr: Value) -> Value {
        let before = self.b.ins().iadd_imm_s(eptr, -1);
        let unit = self.unit(before);
        let mut is = |c: u8| self.b.ins().icmp_imm_u(IntCC::Equal, unit, i64::from(c));
        match self.newline {
            Newline::One(c) => is(c),
            Newline::AnyCrlf => {
                let (cr, lf) = (is(CR), is(LF));
                self.b.ins().bor(cr, lf)
            }
            Newline::Any => {
                // From LF to CR, and NEL.
                let nel = is(0x85);
                let from_lf = self.b.ins().iadd_imm_s(unit, -i64::from(LF));
                let lf_to_cr = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, from_lf, 3);
                self.b.ins().bor(lf_to_cr, nel)
            }
            Newline::Two(first, second) => {
                let is_second = is(second);
                let two = self.b.ins().iadd_imm_s(eptr, -2);
                let room = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, eptr, 2);
                let maybe = self.b.ins().band(is_second, room);
                let (check, done) = (self.b.create_block(), self.b.create_block());
                let result = self.b.append_block_param(done, I8);
                let no = self.b.ins().iconst(I8, 0);
                self.b
                    .ins()
                    .brif(maybe, check, &[], done, &[BlockArg::Value(no)]);
                self.b.switch_to_block(check);
                let unit = self.unit(two);
                let is_first = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::Equal, unit, i64::from(first));
                self.b.ins().jump(done, &[BlockArg::Value(is_first)]);
                self.b.switch_to_block(done);
                result
            }
        }
    }

    /// The end of the subject or a newline at its end, `OP_EODN`.
    fn newline_or_end(&mut self, eptr: Value) -> Value {
        let at_end = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, eptr, self.e.true_end);
        let length = self.newline_at(eptr);
        let is_newline = self.b.ins().icmp_imm_u(IntCC::NotEqual, length, 0);
        let after = self.b.ins().iadd(eptr, length);
        let last = self.b.ins().icmp(IntCC::Equal, after, self.e.true_end);
        let last_newline = self.b.ins().band(is_newline, last);
        self.b.ins().bor(at_end, last_newline)
    }

    /// `^`, `$`, `\A`, `\G`, `\z` and `\Z`.
    pub(super) fn anchor(&mut self, op: u8, next: Block) -> Option<()> {
        let eptr = self.b.use_var(self.eptr);
        let ok = match op {
            OP_CIRC => {
                let at_start = self.b.ins().icmp_imm_u(IntCC::Equal, eptr, 0);
                let notbol = self.flag(F_NOTBOL);
                let ok = self.b.ins().band_not(at_start, notbol);
                // `band_not` leaves the other bits of the flag test.
                self.b.ins().icmp_imm_u(IntCC::NotEqual, ok, 0)
            }
            OP_SOD => self.b.ins().icmp_imm_u(IntCC::Equal, eptr, 0),
            OP_SOM => self.b.ins().icmp(IntCC::Equal, eptr, self.e.start_offset),
            OP_EOD => self
                .b
                .ins()
                .icmp(IntCC::UnsignedGreaterThanOrEqual, eptr, self.e.true_end),
            OP_EODN => self.newline_or_end(eptr),
            OP_DOLL => {
                let noteol = self.flag(F_NOTEOL);
                self.fail_if(noteol, eptr);
                let (only_end, or_newline) = (self.b.create_block(), self.b.create_block());
                let endonly = self.flag(F_DOLLAR_ENDONLY);
                self.b.ins().brif(endonly, only_end, &[], or_newline, &[]);
                self.b.switch_to_block(only_end);
                let short = self
                    .b
                    .ins()
                    .icmp(IntCC::UnsignedLessThan, eptr, self.e.true_end);
                self.fail_if(short, eptr);
                self.b.ins().jump(next, &[]);
                self.b.switch_to_block(or_newline);
                self.newline_or_end(eptr)
            }
            OP_CIRCM => {
                let (first, later) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(eptr, later, &[], first, &[]);
                self.b.switch_to_block(first);
                let notbol = self.flag(F_NOTBOL);
                self.fail_if(notbol, eptr);
                self.b.ins().jump(next, &[]);
                // After a newline, unless it ends the subject.
                self.b.switch_to_block(later);
                let at_end = self.b.ins().icmp(IntCC::Equal, eptr, self.e.len);
                let alt = self.flag(F_ALT_CIRCUMFLEX);
                let ends = self.b.ins().band_not(at_end, alt);
                self.fail_if(ends, eptr);
                self.newline_before(eptr)
            }
            OP_DOLLM => {
                // Before any newline or at the end.
                let (inside, end) = (self.b.create_block(), self.b.create_block());
                let before = self.b.ins().icmp(IntCC::UnsignedLessThan, eptr, self.e.len);
                self.b.ins().brif(before, inside, &[], end, &[]);
                self.b.switch_to_block(end);
                let noteol = self.flag(F_NOTEOL);
                self.fail_if(noteol, eptr);
                self.b.ins().jump(next, &[]);
                self.b.switch_to_block(inside);
                self.newline_at(eptr)
            }
            _ => return None,
        };
        self.b
            .ins()
            .brif(ok, next, &[], self.fail, &[BlockArg::Value(eptr)]);
        Some(())
    }
}
