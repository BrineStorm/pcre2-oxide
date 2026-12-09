//! The IR of one try of a match, made from the instructions of a program.
//!
//! The function runs the instructions in the order of `match()` in
//! pcre2_match.c. Each instruction is a block, and the state of the try
//! lives in variables of the builder. A backtracking point is a record of
//! four words in the buffer of the frames: the position, a word for the
//! instruction, the frame of the group and a tag. The tag of a point is
//! the number of its block of resumption shifted left by one. The tag of
//! the old value of a capture has the low bit set and its slot above it.
//! A test that fails goes to the block that pops the last record, restores
//! a capture or goes on at the block of a point.
//!
//! Each point counts as a frame of the original against the match limit
//! and the depth limit, and the buffer grows at the depth where the frames
//! of the original would outgrow it, so the limits stop a try where they
//! stop the original.

mod char;
mod rep;
#[cfg(test)]
mod tests;

use std::collections::HashMap;

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I32, I64};
use cranelift_codegen::ir::{
    AbiParam, Block, BlockArg, Function, InstBuilder, JumpTableData, MemFlagsData, SigRef,
    Signature, UserFuncName, Value,
};
use cranelift_codegen::isa::OwnedTargetIsa;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use pcre2_oxide::raw::internal::{Inst, Program, NATIVE_MATCH, NATIVE_NOMATCH, NONE, OP_KET};
use pcre2_oxide::raw::{PCRE2_ERROR_DEPTHLIMIT, PCRE2_ERROR_INTERNAL, PCRE2_ERROR_MATCHLIMIT};

pub(crate) use self::char::Newline;
use crate::call::{off, F_EMPTY_FAILS, F_END_ANCHORED, REC};

/// The most instructions of a program with native code. The time of
/// Cranelift grows faster than the size of the function, and a larger
/// program stays on the interpreter.
const MAX_INSTS: usize = 1000;

/// Where a backtracking point goes on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Resume {
    /// Nowhere. The point counts as a frame, and backtracking goes on
    /// before it.
    Fail,
    /// The branch of the whole pattern at an `Alt`.
    OuterNext(u32),
    /// One more character of the lazy repeat at an instruction.
    RepMin(u32),
    /// One character less of the greedy repeat of a character or a type.
    RepMax(u32),
    /// One character less of the greedy repeat of a class.
    RepClass(u32),
}

/// The state of a try.
struct Vars {
    /// The position in the subject.
    eptr: Variable,
    /// The words of the buffer in use, the captures and the records.
    top: Variable,
    /// The points on the buffer.
    depth: Variable,
    calls: Variable,
    /// The furthest and the earliest positions that the try looked at.
    last_used: Variable,
    start_used: Variable,
    /// The words of the captures that are set.
    otop: Variable,
    /// The record of the innermost group.
    group: Variable,
    /// The buffer and its ready words, which change on a call of `room`.
    buf: Variable,
    cap: Variable,
    hot_limit: Variable,
    /// The words of the point that backtracking popped.
    rec_eptr: Variable,
    rec_aux: Variable,
    rec_group: Variable,
}

/// Values that the entry block loads from the `Ctx`. The entry block comes
/// before every other one, so each block can use them.
struct Entry {
    ctx: Value,
    subject: Value,
    len: Value,
    true_end: Value,
    start: Value,
    start_offset: Value,
    tables: Value,
    classes: Value,
    base: Value,
    match_limit: Value,
    depth_limit: Value,
    flags: Value,
}

struct Emitter<'p, 'f> {
    b: FunctionBuilder<'f>,
    prog: &'p Program,
    newline: Newline,
    v: Vars,
    e: Entry,
    /// The block of each instruction.
    blocks: Vec<Block>,
    /// Notes its argument as a used position and backtracks.
    fail: Block,
    /// Pops the last record.
    back: Block,
    /// Writes the counters back to the `Ctx` and returns its argument.
    exit: Block,
    /// The blocks of resumption in the order of their numbers.
    resumes: Vec<(Resume, Block)>,
    numbers: HashMap<Resume, usize>,
    room: SigRef,
}

/// The function of a try of `prog`, or `None` when it has an instruction
/// that the emitter does not cover or is too large.
pub(crate) fn function(isa: &OwnedTargetIsa, prog: &Program, newline: Newline) -> Option<Function> {
    let insts = prog.insts();
    if insts.len() > MAX_INSTS || !insts.iter().all(covered) || isa.pointer_type() != I64 {
        return None;
    }
    let call_conv = isa.default_call_conv();
    let mut sig = Signature::new(call_conv);
    sig.params.push(AbiParam::new(I64));
    sig.returns.push(AbiParam::new(I32));
    let mut room = Signature::new(call_conv);
    room.params.extend([AbiParam::new(I64); 3]);
    room.returns.push(AbiParam::new(I32));

    let mut func = Function::with_name_signature(UserFuncName::default(), sig);
    let mut fctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut func, &mut fctx);
    let room = b.import_signature(room);
    let entry = b.create_block();
    b.append_block_params_for_function_params(entry);
    b.switch_to_block(entry);
    let ctx = b.block_params(entry)[0];
    let mut load = |at: i32| b.ins().load(I64, MemFlagsData::trusted(), ctx, at);
    let e = Entry {
        ctx,
        subject: load(off::SUBJECT),
        len: load(off::LEN),
        true_end: load(off::TRUE_END),
        start: load(off::START),
        start_offset: load(off::START_OFFSET),
        tables: load(off::TABLES),
        classes: load(off::CLASSES),
        base: load(off::BASE),
        match_limit: load(off::MATCH_LIMIT),
        depth_limit: load(off::DEPTH_LIMIT),
        flags: load(off::FLAGS),
    };
    let mut var = || b.declare_var(I64);
    let v = Vars {
        eptr: var(),
        top: var(),
        depth: var(),
        calls: var(),
        last_used: var(),
        start_used: var(),
        otop: var(),
        group: var(),
        buf: var(),
        cap: var(),
        hot_limit: var(),
        rec_eptr: var(),
        rec_aux: var(),
        rec_group: var(),
    };
    let blocks = insts.iter().map(|_| b.create_block()).collect();
    let (fail, back, exit) = (b.create_block(), b.create_block(), b.create_block());
    b.append_block_param(fail, I64);
    b.append_block_param(exit, I32);

    let mut em = Emitter {
        b,
        prog,
        newline,
        v,
        e,
        blocks,
        fail,
        back,
        exit,
        resumes: Vec::new(),
        numbers: HashMap::new(),
        room,
    };
    em.entry()?;
    for i in 0..insts.len() {
        em.inst(i)?;
    }
    em.backtracking()?;
    em.b.seal_all_blocks();
    em.b.finalize(isa.frontend_config());
    Some(func)
}

/// Whether the emitter covers an instruction.
fn covered(inst: &Inst) -> bool {
    match *inst {
        Inst::End
        | Inst::One(_)
        | Inst::Anchor(_)
        | Inst::WordBoundary(_)
        | Inst::Rep { .. }
        | Inst::OuterBra { .. }
        | Inst::Alt { .. } => true,
        // The end of the whole pattern.
        Inst::Ket {
            kind, cap, pops, ..
        } => kind == OP_KET && cap == 0 && !pops,
        _ => false,
    }
}

impl Emitter<'_, '_> {
    fn int(&mut self, n: i64) -> Value {
        self.b.ins().iconst(I64, n)
    }

    fn get(&mut self, var: Variable) -> Value {
        self.b.use_var(var)
    }

    fn set(&mut self, var: Variable, value: Value) {
        self.b.def_var(var, value);
    }

    fn ctx_load(&mut self, at: i32) -> Value {
        self.b
            .ins()
            .load(I64, MemFlagsData::trusted(), self.e.ctx, at)
    }

    fn ctx_store(&mut self, value: Value, at: i32) {
        self.b
            .ins()
            .store(MemFlagsData::trusted(), value, self.e.ctx, at);
    }

    /// A flag of the `Ctx` as a condition.
    fn flag(&mut self, bit: u64) -> Value {
        let set = self.b.ins().band_imm_u(self.e.flags, bit as i64);
        self.b.ins().icmp_imm_u(IntCC::NotEqual, set, 0)
    }

    /// The block of the instruction after `i`.
    fn next(&self, i: usize) -> Option<Block> {
        self.blocks.get(i + 1).copied()
    }

    /// Goes on in a new block when `cond` is false.
    fn branch_if(&mut self, cond: Value, to: Block, args: &[BlockArg]) {
        let cont = self.b.create_block();
        self.b.ins().brif(cond, to, args, cont, &[]);
        self.b.switch_to_block(cont);
    }

    /// Fails with `fold` as a used position when `cond` is true.
    fn fail_if(&mut self, cond: Value, fold: Value) {
        self.branch_if(cond, self.fail, &[BlockArg::Value(fold)]);
    }

    /// Returns `rc` when `cond` is true.
    fn exit_if(&mut self, cond: Value, rc: i32) {
        let rc = self.b.ins().iconst(I32, i64::from(rc));
        self.branch_if(cond, self.exit, &[BlockArg::Value(rc)]);
    }

    fn exit_with(&mut self, rc: i32) {
        let rc = self.b.ins().iconst(I32, i64::from(rc));
        self.b.ins().jump(self.exit, &[BlockArg::Value(rc)]);
    }

    /// The address of the word `at` of the buffer.
    fn word(&mut self, at: Value) -> Value {
        let buf = self.get(self.v.buf);
        let bytes = self.b.ins().ishl_imm_u(at, 3);
        self.b.ins().iadd(buf, bytes)
    }

    /// The state at the start of a try, and its first frame, which counts
    /// as `NEW_FRAME` does without `MATCH_RECURSE`.
    fn entry(&mut self) -> Option<()> {
        self.set(self.v.eptr, self.e.start);
        self.set(self.v.top, self.e.base);
        let zero = self.int(0);
        let none = self.int(-1);
        self.set(self.v.depth, zero);
        self.set(self.v.otop, zero);
        self.set(self.v.group, none);
        for (var, at) in [
            (self.v.calls, off::CALLS),
            (self.v.last_used, off::LAST_USED),
            (self.v.start_used, off::START_USED),
            (self.v.buf, off::BUF),
            (self.v.cap, off::CAP),
            (self.v.hot_limit, off::HOT_LIMIT),
        ] {
            let value = self.ctx_load(at);
            self.set(var, value);
        }
        for var in [self.v.rec_eptr, self.v.rec_aux, self.v.rec_group] {
            self.set(var, zero);
        }

        let calls = self.get(self.v.calls);
        let over = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, calls, self.e.match_limit);
        self.exit_if(over, PCRE2_ERROR_MATCHLIMIT);
        let calls = self.b.ins().iadd_imm_s(calls, 1);
        self.set(self.v.calls, calls);
        let no_depth = self.b.ins().icmp_imm_u(IntCC::Equal, self.e.depth_limit, 0);
        self.exit_if(no_depth, PCRE2_ERROR_DEPTHLIMIT);
        let first = *self.blocks.first()?;
        self.b.ins().jump(first, &[]);
        Some(())
    }

    /// The number of the block of a resumption.
    fn resume(&mut self, at: Resume) -> i64 {
        let n = match self.numbers.get(&at) {
            Some(&n) => n,
            None => {
                let n = self.resumes.len();
                let block = self.b.create_block();
                self.resumes.push((at, block));
                self.numbers.insert(at, n);
                n
            }
        };
        n as i64
    }

    /// A point that goes on at `at`, `RMATCH`. The new frame counts as in
    /// `MATCH_RECURSE` and `NEW_FRAME`: the buffer grows where the frame
    /// would pass its end, then the match limit and the depth limit stop
    /// the try.
    fn push(&mut self, at: Resume, eptr: Value, aux: Value, group: Value) {
        let tag = self.resume(at) << 1;
        let depth = self.get(self.v.depth);
        let depth = self.b.ins().iadd_imm_s(depth, 1);
        self.set(self.v.depth, depth);
        let top = self.get(self.v.top);
        let cap = self.get(self.v.cap);
        let hot_limit = self.get(self.v.hot_limit);
        let deep = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, depth, hot_limit);
        let after = self.b.ins().iadd_imm_s(top, REC as i64);
        let full = self.b.ins().icmp(IntCC::UnsignedGreaterThan, after, cap);
        let slow_path = self.b.ins().bor(deep, full);
        let (slow, fast, store) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        self.b.ins().brif(slow_path, slow, &[], fast, &[]);

        self.b.switch_to_block(slow);
        self.b.set_cold_block(slow);
        let room = self.ctx_load(off::ROOM);
        let call = self
            .b
            .ins()
            .call_indirect(self.room, room, &[self.e.ctx, depth, top]);
        let rc = self.b.inst_results(call)[0];
        let failed = self.b.ins().icmp_imm_u(IntCC::NotEqual, rc, 0);
        self.branch_if(failed, self.exit, &[BlockArg::Value(rc)]);
        for (var, at) in [
            (self.v.buf, off::BUF),
            (self.v.cap, off::CAP),
            (self.v.hot_limit, off::HOT_LIMIT),
        ] {
            let value = self.ctx_load(at);
            self.set(var, value);
        }
        self.limits(depth, true);
        self.b.ins().jump(store, &[]);

        self.b.switch_to_block(fast);
        self.limits(depth, false);
        self.b.ins().jump(store, &[]);

        self.b.switch_to_block(store);
        let calls = self.get(self.v.calls);
        let calls = self.b.ins().iadd_imm_s(calls, 1);
        self.set(self.v.calls, calls);
        let addr = self.word(top);
        let tag = self.int(tag);
        for (k, value) in [eptr, aux, group, tag].into_iter().enumerate() {
            self.b
                .ins()
                .store(MemFlagsData::trusted(), value, addr, 8 * k as i32);
        }
        self.set(self.v.top, after);
    }

    /// The match limit, and the depth limit when the depth has reached
    /// the lower of it and the depth of growth.
    fn limits(&mut self, depth: Value, with_depth: bool) {
        let calls = self.get(self.v.calls);
        let over = self
            .b
            .ins()
            .icmp(IntCC::UnsignedGreaterThanOrEqual, calls, self.e.match_limit);
        self.exit_if(over, PCRE2_ERROR_MATCHLIMIT);
        if with_depth {
            let over =
                self.b
                    .ins()
                    .icmp(IntCC::UnsignedGreaterThanOrEqual, depth, self.e.depth_limit);
            self.exit_if(over, PCRE2_ERROR_DEPTHLIMIT);
        }
    }

    fn inst(&mut self, i: usize) -> Option<()> {
        self.b.switch_to_block(*self.blocks.get(i)?);
        match *self.prog.insts().get(i)? {
            Inst::End => self.end(),
            Inst::One(item) => {
                let next = self.next(i)?;
                self.one(item, next)?;
            }
            Inst::Anchor(op) => {
                let next = self.next(i)?;
                self.anchor(op, next)?;
            }
            Inst::WordBoundary(boundary) => {
                let next = self.next(i)?;
                self.word_boundary(boundary, next);
            }
            Inst::Rep {
                item,
                mode,
                min,
                max,
            } => self.rep(i, item, mode, min, max)?,
            Inst::OuterBra { next } => {
                let after = self.next(i)?;
                let at = if next == NONE {
                    Resume::Fail
                } else {
                    Resume::OuterNext(next)
                };
                let eptr = self.get(self.v.eptr);
                let group = self.get(self.v.group);
                let zero = self.int(0);
                self.push(at, eptr, zero, group);
                self.b.ins().jump(after, &[]);
            }
            Inst::Alt { ket, .. } => {
                let ket = *self.blocks.get(ket as usize)?;
                self.b.ins().jump(ket, &[]);
            }
            Inst::Ket { .. } => {
                let next = self.next(i)?;
                self.b.ins().jump(next, &[]);
            }
            _ => return None,
        }
        Some(())
    }

    /// `OP_END`, as `end()` of the interpreter has it.
    fn end(&mut self) {
        let eptr = self.get(self.v.eptr);
        let empty = self.b.ins().icmp(IntCC::Equal, eptr, self.e.start);
        let refused = self.flag(F_EMPTY_FAILS);
        let empty_refused = self.b.ins().band(empty, refused);
        self.fail_if(empty_refused, eptr);
        let short = self.b.ins().icmp(IntCC::UnsignedLessThan, eptr, self.e.len);
        let anchored = self.flag(F_END_ANCHORED);
        let short_anchored = self.b.ins().band(short, anchored);
        self.fail_if(short_anchored, eptr);
        let otop = self.get(self.v.otop);
        self.ctx_store(eptr, off::END);
        self.ctx_store(otop, off::OTOP);
        self.exit_with(NATIVE_MATCH);
    }

    /// The blocks that fail, backtrack, resume and exit.
    fn backtracking(&mut self) -> Option<()> {
        // A failed test notes how far it looked, `RRETURN`.
        self.b.switch_to_block(self.fail);
        let fold = self.b.block_params(self.fail)[0];
        let last_used = self.get(self.v.last_used);
        let last_used = self.b.ins().umax(last_used, fold);
        self.set(self.v.last_used, last_used);
        self.b.ins().jump(self.back, &[]);

        // The last record goes. A capture gets its old value back, and a
        // point goes on at its block.
        self.b.switch_to_block(self.back);
        let top = self.get(self.v.top);
        let empty = self
            .b
            .ins()
            .icmp(IntCC::UnsignedLessThanOrEqual, top, self.e.base);
        let nomatch = self.b.ins().iconst(I32, i64::from(NATIVE_NOMATCH));
        self.branch_if(empty, self.exit, &[BlockArg::Value(nomatch)]);
        let top = self.b.ins().iadd_imm_s(top, -(REC as i64));
        self.set(self.v.top, top);
        let addr = self.word(top);
        let [eptr, aux, group, tag] =
            [0, 8, 16, 24].map(|at| self.b.ins().load(I64, MemFlagsData::trusted(), addr, at));
        let (restore, point) = (self.b.create_block(), self.b.create_block());
        let is_capture = self.b.ins().band_imm_u(tag, 1);
        self.b.ins().brif(is_capture, restore, &[], point, &[]);

        self.b.switch_to_block(restore);
        let slot = self.b.ins().ushr_imm_u(tag, 1);
        let addr = self.word(slot);
        self.b.ins().store(MemFlagsData::trusted(), eptr, addr, 0);
        self.b.ins().store(MemFlagsData::trusted(), aux, addr, 8);
        self.set(self.v.otop, group);
        self.b.ins().jump(self.back, &[]);

        self.b.switch_to_block(point);
        let depth = self.get(self.v.depth);
        let depth = self.b.ins().iadd_imm_s(depth, -1);
        self.set(self.v.depth, depth);
        self.set(self.v.rec_eptr, eptr);
        self.set(self.v.rec_aux, aux);
        self.set(self.v.rec_group, group);
        let number = self.b.ins().ushr_imm_u(tag, 1);
        let number = self.b.ins().ireduce(I32, number);
        // The table of the blocks of resumption is made last, as a
        // resumption may make new ones.
        let dispatch = self.b.create_block();
        self.b.append_block_param(dispatch, I32);
        self.b.ins().jump(dispatch, &[BlockArg::Value(number)]);

        let mut n = 0;
        while let Some(&(at, block)) = self.resumes.get(n) {
            self.b.switch_to_block(block);
            self.resumption(at)?;
            n += 1;
        }

        let internal = self.b.create_block();
        self.b.switch_to_block(internal);
        self.exit_with(PCRE2_ERROR_INTERNAL);
        let table: Vec<_> = self
            .resumes
            .iter()
            .map(|&(_, block)| self.b.func.dfg.block_call(block, &[]))
            .collect();
        let default = self.b.func.dfg.block_call(internal, &[]);
        let table = self
            .b
            .create_jump_table(JumpTableData::new(default, &table));
        self.b.switch_to_block(dispatch);
        let number = self.b.block_params(dispatch)[0];
        self.b.ins().br_table(number, table);

        // The counters go back to the `Ctx`.
        self.b.switch_to_block(self.exit);
        let rc = self.b.block_params(self.exit)[0];
        for (var, at) in [
            (self.v.calls, off::CALLS),
            (self.v.last_used, off::LAST_USED),
            (self.v.start_used, off::START_USED),
        ] {
            let value = self.get(var);
            self.ctx_store(value, at);
        }
        self.b.ins().return_(&[rc]);
        Some(())
    }

    /// The body of a block of resumption.
    fn resumption(&mut self, at: Resume) -> Option<()> {
        match at {
            Resume::Fail => {
                self.b.ins().jump(self.back, &[]);
            }
            // The next branch of the whole pattern, `GROUPLOOP` at depth 0.
            Resume::OuterNext(alt) => {
                let Inst::Alt { next, .. } = *self.prog.insts().get(alt as usize)? else {
                    return None;
                };
                let after = self.next(alt as usize)?;
                let eptr = self.get(self.v.rec_eptr);
                let group = self.get(self.v.rec_group);
                let then = if next == NONE {
                    Resume::Fail
                } else {
                    Resume::OuterNext(next)
                };
                let zero = self.int(0);
                self.push(then, eptr, zero, group);
                self.set(self.v.eptr, eptr);
                self.set(self.v.group, group);
                self.b.ins().jump(after, &[]);
            }
            Resume::RepMin(_) | Resume::RepMax(_) | Resume::RepClass(_) => {
                self.rep_resumption(at)?;
            }
        }
        Some(())
    }
}
