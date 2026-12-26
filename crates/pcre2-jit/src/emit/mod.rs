//! The IR of the tries of a match, made from the instructions of a program.
//!
//! `tries` makes the function and `char` the tests of single code units,
//! which both write through the `Emitter`.

mod char;
#[cfg(test)]
mod tests;
mod tries;

use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::I64;
use cranelift_codegen::ir::{Block, BlockArg, InstBuilder, MemFlagsData, TrapCode, Value};
use cranelift_frontend::{FunctionBuilder, Variable};
use pcre2_oxide::raw::internal::Program;

pub(crate) use self::char::Newline;
pub(crate) use self::tries::{function, Emitted};

/// The trap of an access outside the subject or the buffer.
const OUTSIDE: TrapCode = TrapCode::unwrap_user(1);

/// Values that the entry block loads from the `Ctx`. The entry block comes
/// before every other one, so each block can use them.
struct Entry {
    ctx: Value,
    subject: Value,
    len: Value,
    true_end: Value,
    start_offset: Value,
    tables: Value,
    classes: Value,
    flags: Value,
}

struct Emitter<'p, 'f> {
    b: FunctionBuilder<'f>,
    prog: &'p Program,
    newline: Newline,
    /// The position in the subject.
    eptr: Variable,
    e: Entry,
    /// Where a failed test goes, with the position that it looked at.
    fail: Block,
}

impl Emitter<'_, '_> {
    fn int(&mut self, n: i64) -> Value {
        self.b.ins().iconst(I64, n)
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

    /// In a debug build, stops the program when `count` units from `at` are
    /// not below `end`. The fuzzers look for such a stop.
    fn check_inside(&mut self, at: Value, count: i64, end: Value) {
        if !cfg!(debug_assertions) {
            return;
        }
        // Two tests, as `at + count` can wrap.
        let outside = IntCC::UnsignedGreaterThanOrEqual;
        let first = self.b.ins().icmp(outside, at, end);
        let last = self.b.ins().iadd_imm_s(at, count - 1);
        let last = self.b.ins().icmp(outside, last, end);
        let bad = self.b.ins().bor(first, last);
        self.b.ins().trapnz(bad, OUTSIDE);
    }
}
