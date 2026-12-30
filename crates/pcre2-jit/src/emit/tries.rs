//! The function of the tries of a match. A failed test jumps straight
//! to the place that goes on, the state of a repeat lives in variables and
//! only repeated groups use the stack. The code counts at least as many
//! frames as the interpreter and turns back when a limit or the room ends.

use std::collections::HashMap;
use std::sync::Arc;

use cranelift_codegen::entity::EntityRef;
use cranelift_codegen::ir::condcodes::IntCC;
use cranelift_codegen::ir::types::{I16, I32, I64, I8, I8X16};
use cranelift_codegen::ir::{
    AbiParam, Block, BlockArg, Function, InstBuilder, MemFlagsData, SigRef, Signature, StackSlot,
    StackSlotData, StackSlotKind, UserFuncName, Value,
};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext, Variable};
use pcre2_oxide::raw::internal::{
    Caps, FirstUnits, Inst, Item, Program, RepMode, Wide, CTYPES_OFFSET, CTYPE_WORD, FCC_OFFSET,
    LCC_OFFSET, NATIVE_MATCH, NATIVE_NOMATCH, NONE, OP_KET, OP_KETRMAX, OP_KETRMIN, OP_KETRPOS,
    UNLIMITED,
};

use super::{Emitter, Entry, Newline};
use crate::call::{off, Needs, BAIL, F_EMPTY_FAILS, F_END_ANCHORED, LONG_BROKEN, LONG_NO, ROOM};
use crate::codegen::{asker, comparer};

/// The variables of the state of constructs that stay in registers. The
/// state of the others lives in slots of the frame, which keeps the work
/// of the register allocator on a long program down.
const IN_REGISTERS: usize = 6;
/// The starts that the wide search looks at one by one first.
const NEAR: i64 = 4;

type Set = [bool; 256];

/// The first unit that starts a character of more than two bytes.
const LONG: usize = 0xe0;

/// The function of a pattern with what its caller has to know.
pub(crate) struct Emitted {
    pub func: Function,
    /// The map of the first code units that the emitter found, after those
    /// of the classes.
    pub map: Option<[u8; 32]>,
    pub needs: Needs,
}

struct Tries<'p, 'f> {
    em: Emitter<'p, 'f>,
    tables: &'p [u8],
    /// The ket of the bracket at an index.
    kets: Vec<usize>,
    eptr: Variable,
    /// The frames left below the limit.
    left: Variable,
    start: Variable,
    /// The last start that the failed try rules out.
    skip: Variable,
    /// The place after the code unit that a match must have, up to which
    /// a try is known to have one.
    req: Variable,
    sp: Variable,
    /// The start that `\K` sets, when the pattern has one.
    begin: Option<Variable>,
    map: Option<[u8; 32]>,
    /// The search for the next start passes starts that the one of the
    /// interpreter tries.
    passes: bool,
    buf: Value,
    stack_end: Value,
    reserve: i64,
    bail: Block,
    room: Block,
    room_used: bool,
    pushed: bool,
    matched: Block,
    /// Inside a repeated group, where the state goes to the stack.
    nested: bool,
    /// Inside a repeated group, where a capture can have an old value.
    again: bool,
    /// Every match passes here, so a capture needs no undoing.
    sure: bool,
    leads: Vec<usize>,
    /// Characters of more than two bytes go to the interpreter, since the
    /// starts that `leads` passes could match one in another branch.
    long_bails: bool,
    /// The signature of `asker()` and `comparer()` and the place of their
    /// answer, when the code calls one.
    long_sig: Option<(SigRef, StackSlot)>,
    /// The first and the last unit that a word boundary or an assertion
    /// looked at, when the pattern has one, as the text that a match used.
    used: Option<(Variable, Variable)>,
    one_branch: bool,
    /// Literal characters are compared one by one, so that `eptr` tells
    /// where they fail.
    apart: bool,
    /// The slots of the variables past `IN_REGISTERS`.
    slots: HashMap<usize, StackSlot>,
    made: usize,
    /// The frames that the interpreter has here at most, finished iterations
    /// aside, and the most of them anywhere.
    live: usize,
    most: usize,
    /// The words that the code has on its stack here at least.
    low: usize,
    /// The most frames and the least words of a finished iteration, for the
    /// group with the most frames to a word.
    iteration: (usize, usize),
}

/// How a bracket runs its branches.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Runs {
    /// The last branch takes no frame.
    InPlace,
    /// Each branch takes a frame.
    Frames,
    /// Each branch takes a frame, and nothing goes back into them.
    Once,
    /// A condition picks the branch.
    Cond {
        /// Whether the branch takes a frame.
        frames: bool,
    },
}

/// What a repeat takes at each step.
#[derive(Clone, Copy)]
enum Step {
    Item(Item),
    /// `\R`, with whether it takes all the Unicode newlines.
    Newline {
        unicode: bool,
    },
    /// The text of a capture that has one, which is not empty.
    Text {
        caps: Caps,
        caseless: bool,
    },
}

/// Whether a bracket can match no times at all.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Zero {
    No,
    /// After the tries with the bracket.
    Last,
    /// Before them.
    First,
}

/// A bracket that nothing goes back into after its end.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Once {
    /// A positive assertion.
    Is,
    /// A negative assertion.
    Not,
    /// An atomic group.
    Group,
}

/// The function of the tries of `prog`, or `None` when the emitter does not
/// cover it.
pub(crate) fn function(
    isa: &OwnedTargetIsa,
    prog: &Program,
    newline: Newline,
    tables: &[u8],
) -> Option<Emitted> {
    let insts = prog.insts();
    if insts.len() < 3 || isa.pointer_type() != I64 {
        return None;
    }
    // The newlines above 127 have other bytes in UTF-8.
    let dot = |inst: &Inst| {
        matches!(
            *inst,
            Inst::One(Item::Any)
                | Inst::Rep {
                    item: Item::Any,
                    ..
                }
        )
    };
    if prog.utf() && !matches!(newline, Newline::One(n) if n < 0x80) && insts.iter().any(dot) {
        return None;
    }
    let mut kets = vec![usize::MAX; insts.len()];
    for (k, inst) in insts.iter().enumerate() {
        if let Inst::Ket { bra, .. } = *inst {
            *kets.get_mut(bra as usize)? = k;
        }
    }
    let mut reserve = 6 * insts.len() + 8;
    // Each assertion, atomic group and possessive group saves the captures
    // in it, also those of the ones inside, and its place on the stack.
    for (at, inst) in insts.iter().enumerate() {
        let ket = match *inst {
            Inst::Look { end, .. } => end as usize,
            Inst::Once { .. } | Inst::Group { .. } => *kets.get(at)?,
            _ => continue,
        };
        let possessive = matches!(
            insts.get(ket),
            Some(Inst::Ket {
                kind: OP_KETRPOS,
                ..
            })
        );
        if possessive || !matches!(inst, Inst::Group { .. }) {
            let inside = insts.get(at..=ket)?;
            let caps = inside.iter().filter(|inst| match **inst {
                Inst::Ket { cap, .. } => cap != 0,
                _ => false,
            });
            reserve += 2 * caps.count() + 1;
        }
    }

    let mut sig = Signature::new(isa.default_call_conv());
    sig.params.push(AbiParam::new(I64));
    sig.returns.push(AbiParam::new(I32));
    let mut func = Function::with_name_signature(UserFuncName::default(), sig);
    let mut fctx = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut func, &mut fctx);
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
        start_offset: load(off::START_OFFSET),
        tables: load(off::TABLES),
        classes: load(off::CLASSES),
        flags: load(off::FLAGS),
    };
    let buf = load(off::BUF);
    let stack = load(off::STACK);
    let stack_end = load(off::STACK_END);
    let first = load(off::START);
    let known = load(off::REQ);
    let eptr = b.declare_var(I64);
    let left = b.declare_var(I64);
    let start = b.declare_var(I64);
    let skip = b.declare_var(I64);
    let req = b.declare_var(I64);
    let sp = b.declare_var(I64);
    let begin = insts.contains(&Inst::SetStart).then(|| b.declare_var(I64));
    let peeks = insts
        .iter()
        .any(|inst| matches!(inst, Inst::WordBoundary(_) | Inst::Look { .. }));
    let used = peeks.then(|| (b.declare_var(I64), b.declare_var(I64)));
    let bail = b.create_block();
    let room = b.create_block();
    let matched = b.create_block();
    let em = Emitter {
        b,
        prog,
        newline,
        eptr,
        e,
        fail: bail,
    };
    let mut tries = Tries {
        em,
        tables,
        kets,
        eptr,
        left,
        start,
        skip,
        req,
        sp,
        begin,
        map: None,
        passes: false,
        buf,
        stack_end,
        reserve: 8 * reserve as i64,
        bail,
        room,
        room_used: false,
        pushed: false,
        matched,
        nested: false,
        again: false,
        sure: false,
        leads: Vec::new(),
        long_bails: false,
        long_sig: None,
        used,
        one_branch: false,
        apart: false,
        slots: HashMap::new(),
        made: 0,
        live: 0,
        most: 0,
        low: 0,
        iteration: (0, 1),
    };
    (tries.leads, tries.long_bails) = tries.find_leads().unwrap_or_default();
    tries.set(start, first);
    tries.set(req, known);
    tries.set(sp, stack);
    tries.tries()?;
    // The starts that the code passes would take these frames at most.
    let spare = if tries.leads.is_empty() && !tries.passes {
        0
    } else {
        insts.len() as u32 + 2
    };
    let map = tries.map;
    let needs = Needs {
        spare,
        reserve,
        depth: tries.most,
        iteration: tries.iteration,
        stackless: !tries.pushed && !tries.room_used,
    };
    tries.em.b.seal_all_blocks();
    tries.em.b.finalize(isa.frontend_config());
    Some(Emitted { func, map, needs })
}

/// The code units that a character of UTF-8 can start with.
fn character_starts() -> Set {
    std::array::from_fn(|c| c & 0xc0 != 0x80)
}

/// The ranges of a set.
fn ranges(set: &Set) -> Vec<(u8, u8)> {
    let mut list = Vec::new();
    let mut c = 0;
    while c < 256 {
        if !set[c] {
            c += 1;
            continue;
        }
        let low = c;
        while c < 256 && set[c] {
            c += 1;
        }
        list.push((low as u8, (c - 1) as u8));
    }
    list
}

impl<'p> Tries<'p, '_> {
    fn insts(&self) -> &'p [Inst] {
        let prog: &'p Program = self.em.prog;
        prog.insts()
    }

    fn block(&mut self) -> Block {
        self.em.b.create_block()
    }

    fn var(&mut self) -> Variable {
        let var = self.em.b.declare_var(I64);
        if self.made >= IN_REGISTERS {
            let data = StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3);
            let slot = self.em.b.create_sized_stack_slot(data);
            self.slots.insert(var.index(), slot);
        }
        self.made += 1;
        var
    }

    fn at(&mut self, block: Block) {
        self.em.b.switch_to_block(block);
    }

    fn get(&mut self, var: Variable) -> Value {
        match self.slots.get(&var.index()) {
            Some(&slot) => self.em.b.ins().stack_load(I64, I64, slot, 0),
            None => self.em.b.use_var(var),
        }
    }

    fn set(&mut self, var: Variable, value: Value) {
        match self.slots.get(&var.index()) {
            Some(&slot) => {
                self.em.b.ins().stack_store(I64, value, slot, 0);
            }
            None => self.em.b.def_var(var, value),
        }
    }

    fn jump(&mut self, to: Block) {
        self.em.b.ins().jump(to, &[]);
    }

    fn jump_with(&mut self, to: Block, value: Value) {
        self.em.b.ins().jump(to, &[BlockArg::Value(value)]);
    }

    fn br(&mut self, cond: Value, yes: Block, no: Block) {
        self.em.b.ins().brif(cond, yes, &[], no, &[]);
    }

    fn add(&mut self, value: Value, n: i64) -> Value {
        self.em.b.ins().iadd_imm_s(value, n)
    }

    fn cmp(&mut self, cc: IntCC, a: Value, b: Value) -> Value {
        self.em.b.ins().icmp(cc, a, b)
    }

    fn ret(&mut self, rc: i32) {
        let rc = self.em.b.ins().iconst(I32, i64::from(rc));
        self.em.b.ins().return_(&[rc]);
    }

    fn load(&mut self, addr: Value, at: i32) -> Value {
        self.em.b.ins().load(I64, MemFlagsData::trusted(), addr, at)
    }

    fn store(&mut self, value: Value, addr: Value, at: i32) {
        self.em
            .b
            .ins()
            .store(MemFlagsData::trusted(), value, addr, at);
    }

    fn with_param(&mut self) -> Block {
        let block = self.block();
        self.em.b.append_block_param(block, I64);
        block
    }

    fn param(&self, block: Block) -> Value {
        self.em.b.block_params(block)[0]
    }

    /// Goes on when `ok` is true.
    fn need(&mut self, ok: Value, fail: Block) {
        let next = self.block();
        self.br(ok, next, fail);
        self.at(next);
    }

    /// Counts a frame, and turns back at the limit.
    fn count(&mut self) {
        let n = self.get(self.left);
        let ok = self.block();
        self.br(n, ok, self.bail);
        self.at(ok);
        let n = self.add(n, -1);
        self.set(self.left, n);
        self.live += 1;
        self.most = self.most.max(self.live);
    }

    fn push(&mut self, words: &[Value]) {
        self.pushed = true;
        let sp = self.get(self.sp);
        // A debug build checks that the room test of the iteration left
        // enough words for the pushes after it.
        self.em
            .check_inside(sp, 8 * words.len() as i64, self.stack_end);
        for (k, &word) in words.iter().enumerate() {
            self.store(word, sp, 8 * k as i32);
        }
        let sp = self.add(sp, 8 * words.len() as i64);
        self.set(self.sp, sp);
        self.low += words.len();
    }

    fn pop<const N: usize>(&mut self) -> [Value; N] {
        let sp = self.get(self.sp);
        let sp = self.add(sp, -8 * N as i64);
        self.set(self.sp, sp);
        std::array::from_fn(|k| self.load(sp, 8 * k as i32))
    }

    /// Writes a block apart and goes on where the code was.
    fn aside(&mut self, block: Block, write: impl FnOnce(&mut Self)) {
        let on = self.block();
        self.jump(on);
        self.at(block);
        write(self);
        self.at(on);
    }

    /// Notes a number for the way back.
    fn mark(&mut self, var: Variable, n: i64) {
        let n = self.em.int(n);
        if self.nested {
            self.push(&[n]);
        } else {
            self.set(var, n);
        }
    }

    /// The branches of a bracket, each from its first instruction to the
    /// `Alt` or the ket after it.
    fn branches(&self, bra: usize, ket: usize) -> Option<Vec<(usize, usize)>> {
        let insts = self.insts();
        let (Inst::OuterBra { next }
        | Inst::Bra { next }
        | Inst::Group { next }
        | Inst::Once { next }
        | Inst::Cond { next }
        | Inst::Look { next, .. }) = *insts.get(bra)?
        else {
            return None;
        };
        let (mut next, mut from, mut list) = (next, bra + 1, Vec::new());
        while next != NONE {
            let alt = next as usize;
            list.push((from, alt));
            from = alt + 1;
            let Inst::Alt { next: n, .. } = *insts.get(alt)? else {
                return None;
            };
            next = n;
        }
        list.push((from, ket));
        Some(list)
    }

    /// Whether the instructions leave a place to go back to.
    fn has_choice(&self, from: usize, to: usize) -> bool {
        let gives_back = |inst: &Inst| match *inst {
            Inst::Rep { mode, min, max, .. }
            | Inst::NewlineRep { mode, min, max, .. }
            | Inst::RefRep { mode, min, max, .. } => min != max && mode != RepMode::Possessive,
            _ => false,
        };
        self.has_turns(from, to) || self.insts()[from..to].iter().any(gives_back)
    }

    /// Whether a match can go past some of the instructions or repeat them.
    fn has_turns(&self, from: usize, to: usize) -> bool {
        self.insts()[from..to].iter().any(|inst| match *inst {
            Inst::Alt { .. }
            | Inst::BraZero { .. }
            | Inst::BraMinZero { .. }
            | Inst::Cond { .. } => true,
            Inst::Ket { kind, .. } => kind != OP_KET,
            _ => false,
        })
    }

    fn has_capture(&self, from: usize, to: usize) -> bool {
        !self.captures(from, to).is_empty()
    }

    /// The captures that the instructions set.
    fn captures(&self, from: usize, to: usize) -> Vec<u16> {
        let caps = self.insts()[from..to]
            .iter()
            .filter_map(|inst| match *inst {
                Inst::Ket { cap, .. } if cap != 0 => Some(cap),
                _ => None,
            });
        let mut caps: Vec<u16> = caps.collect();
        caps.sort_unstable();
        caps.dedup();
        caps
    }

    /// Whether a capture can have a value before the group that sets it.
    fn has_old(&self, cap: u16) -> bool {
        let sets = |inst: &&Inst| matches!(inst, Inst::Ket { cap: c, .. } if *c == cap);
        self.again || self.insts().iter().filter(sets).count() > 1
    }

    fn tries(&mut self) -> Option<()> {
        let ket = *self.kets.first()?;
        let branches = self.branches(0, ket)?;
        let last = branches.len() - 1;
        self.one_branch = last == 0;
        let (begin, again) = (self.block(), self.block());
        self.jump(begin);
        self.at(begin);
        let s = self.get(self.start);
        self.set(self.skip, s);
        // `pcre2_match.c` sets both used pointers to each start of a try.
        if let Some((lo, hi)) = self.used {
            self.set(lo, s);
            self.set(hi, s);
        }
        self.required(s);
        // Already less one for the first frame.
        let limit = self.em.ctx_load(off::MATCH_LIMIT);
        self.set(self.left, limit);
        for (k, &(from, to)) in branches.iter().enumerate() {
            let next = if k == last { again } else { self.block() };
            let s = self.get(self.start);
            self.set(self.eptr, s);
            if let Some(begin) = self.begin {
                self.set(begin, s);
            }
            self.live = 0;
            self.count();
            self.sure = last == 0 && !self.refers_ahead();
            let fail = self.seq(from, to, next)?;
            self.end(fail);
            if k != last {
                self.at(next);
            }
        }
        self.next_start(again, begin);

        self.at(self.matched);
        let (e, s) = (self.get(self.eptr), self.get(self.start));
        self.em.ctx_store(e, off::END);
        self.em.ctx_store(s, off::START);
        let (first, last) = match self.used {
            Some((lo, hi)) => {
                let hi = self.get(hi);
                (self.get(lo), self.em.b.ins().umax(hi, e))
            }
            None => (s, e),
        };
        // The start that `\K` sets goes out in this place.
        let first = self.begin.map_or(first, |begin| self.get(begin));
        self.em.ctx_store(first, off::START_USED);
        self.em.ctx_store(last, off::LAST_USED);
        self.ret(NATIVE_MATCH);

        self.em.b.set_cold_block(self.bail);
        self.at(self.bail);
        self.ret(BAIL);

        if self.room_used {
            self.em.b.set_cold_block(self.room);
            self.at(self.room);
            let s = self.get(self.start);
            self.em.ctx_store(s, off::START);
            self.ret(ROOM);
        }
        Some(())
    }

    /// The search for the code unit that every match has after its first
    /// one, before a try at `s`, as `pcre2_match()` has it before a call of
    /// `match()`. A try before the place where one was found needs none.
    /// Without one no later start matches either.
    fn required(&mut self, s: Value) {
        let Some((a, b)) = self.em.prog.required() else {
            return;
        };
        let after = i64::from(matches!(self.em.prog.first(), FirstUnits::Unit(..)));
        let (ok, seek, inside, none) = (self.block(), self.block(), self.block(), self.block());
        let found = self.with_param();
        let from = self.add(s, after);
        let known = self.get(self.req);
        let have = self.cmp(IntCC::UnsignedLessThan, from, known);
        self.br(have, ok, seek);

        self.at(seek);
        let len = self.em.e.len;
        let before = self.cmp(IntCC::UnsignedLessThan, from, len);
        self.br(before, inside, none);
        self.at(inside);
        let last = self.add(len, -1);
        let set: Set = std::array::from_fn(|c| c == usize::from(a) || c == usize::from(b));
        let tail = self.wide_scan(from, last, &ranges(&set), &[], found);
        self.scan(tail, last, Some(&set), found);
        self.jump(none);

        self.em.b.set_cold_block(none);
        self.at(none);
        self.em.ctx_store(len, off::START);
        self.ret(NATIVE_NOMATCH);

        self.at(found);
        let at = self.param(found);
        let next = self.add(at, 1);
        self.set(self.req, next);
        self.jump(ok);
        self.at(ok);
    }

    /// The end of a branch of the pattern.
    fn end(&mut self, fail: Block) {
        let flags = self.em.ctx_load(off::FLAGS);
        self.em.e.flags = flags;
        let bits = (F_EMPTY_FAILS | F_END_ANCHORED) as i64;
        let bits = self.em.b.ins().band_imm_u(flags, bits);
        let check = self.block();
        self.em.b.set_cold_block(check);
        self.br(bits, check, self.matched);
        self.at(check);
        let (e, s, len) = (self.get(self.eptr), self.get(self.start), self.em.e.len);
        let empty = self.cmp(IntCC::Equal, e, s);
        let fails = self.em.flag(F_EMPTY_FAILS);
        let fails = self.em.b.ins().icmp_imm_u(IntCC::NotEqual, fails, 0);
        let one = self.em.b.ins().band(empty, fails);
        let before = self.cmp(IntCC::UnsignedLessThan, e, len);
        let anchored = self.em.flag(F_END_ANCHORED);
        let anchored = self.em.b.ins().icmp_imm_u(IntCC::NotEqual, anchored, 0);
        let two = self.em.b.ins().band(before, anchored);
        let bad = self.em.b.ins().bor(one, two);
        self.br(bad, fail, self.matched);
    }

    /// The search of the next start after a failed try.
    fn next_start(&mut self, again: Block, begin: Block) {
        self.at(again);
        let done = self.get(self.skip);
        let last = self.em.ctx_load(off::LAST_START);
        let first = self.em.prog.first();
        let own = match first {
            FirstUnits::Any => self.own_first(),
            _ => None,
        };
        self.passes = own.is_some();
        self.map = own.map(|set| {
            std::array::from_fn(|k| (0..8).fold(0, |bits, c| bits | u8::from(set[8 * k + c]) << c))
        });
        let set: Option<Set> = match &first {
            FirstUnits::Any => own.or(self.em.prog.utf().then(character_starts)),
            FirstUnits::Unit(a, b) => Some(std::array::from_fn(|c| {
                c == usize::from(*a) || c == usize::from(*b)
            })),
            FirstUnits::Map(bits) => Some(std::array::from_fn(|c| bits[c / 8] >> (c % 8) & 1 != 0)),
        };
        let list = set.as_ref().map(ranges).unwrap_or_default();
        // Nearly every character is a start when nothing is known of it.
        let any = first == FirstUnits::Any && own.is_none();
        let wide = !any && (1..=4).contains(&list.len());
        let found = self.with_param();
        let from = self.add(done, 1);
        if let Some(before) = self.unit_before() {
            // The skipped starts would take frames too.
            self.passes = true;
            // The unit before the start and the one at it, both in one look.
            let hit = self.with_param();
            // The last start is after 0 when a start is left.
            let (go, on) = (self.block(), self.block());
            let left = self.cmp(IntCC::UnsignedGreaterThan, last, done);
            self.br(left, go, on);
            self.at(go);
            let lower = self.add(last, -1);
            let second = if wide { list.clone() } else { Vec::new() };
            let q = self.wide_scan(done, lower, &before, &second, hit);
            let s = self.add(q, 1);
            self.scan(s, last, set.as_ref(), found);
            self.jump(on);
            self.at(hit);
            let q = self.param(hit);
            let s = self.add(q, 1);
            self.jump_with(found, s);
            self.at(on);
        } else if wide {
            // A few code units are rare in text, and the wide search starts
            // at once. More of them are often near.
            let few = set
                .as_ref()
                .is_some_and(|set| set.iter().filter(|on| **on).count() <= 8);
            let s = if few {
                from
            } else {
                let near = self.add(done, NEAR);
                let near = self.em.b.ins().umin(last, near);
                self.scan(from, near, set.as_ref(), found)
            };
            let second = self.second_units().map(|set| ranges(&set));
            let second = second.filter(|list| list.len() <= 4).unwrap_or_default();
            let tail = self.wide_scan(s, last, &list, &second, found);
            self.scan(tail, last, set.as_ref(), found);
        } else {
            self.scan(from, last, set.as_ref(), found);
        }
        let done = self.em.b.ins().umax(done, last);
        self.em.ctx_store(done, off::START);
        self.ret(NATIVE_NOMATCH);

        self.at(found);
        let s = self.param(found);
        self.set(self.start, s);
        self.jump(begin);
    }

    /// The code units that a match can start with, by the first items of
    /// the branches. The study of a pattern gives none for a property.
    fn own_first(&self) -> Option<Set> {
        let ket = *self.kets.first()?;
        let mut all = [false; 256];
        for (mut i, _) in self.branches(0, ket)? {
            let set = loop {
                match *self.insts().get(i)? {
                    // A repeat or a group in it can take many frames, which
                    // a start that is passed would not count.
                    Inst::Look { end, .. } => {
                        let end = end as usize;
                        let mut items = self.insts().get(i + 1..end)?.iter();
                        if items.any(|item| {
                            matches!(
                                item,
                                Inst::Rep { .. }
                                    | Inst::NewlineRep { .. }
                                    | Inst::RefRep { .. }
                                    | Inst::Call { .. }
                                    | Inst::Ket { .. }
                            )
                        }) {
                            return None;
                        }
                        i = end + 1;
                    }
                    Inst::SetStart
                    | Inst::WordBoundary(_)
                    | Inst::Bra { next: NONE }
                    | Inst::Group { next: NONE }
                    | Inst::Once { next: NONE } => i += 1,
                    Inst::One(item) => break self.lead_set(item, false)?,
                    Inst::Rep { item, min, .. } if min > 0 => break self.lead_set(item, true)?,
                    _ => return None,
                }
            };
            for (one, on) in all.iter_mut().zip(set) {
                *one |= on;
            }
        }
        if self.em.prog.utf() {
            for (one, start) in all.iter_mut().zip(character_starts()) {
                *one &= start;
            }
        }
        Some(all)
    }

    /// The code units that every match has right after its first one, when
    /// each branch starts with two characters.
    fn second_units(&self) -> Option<Set> {
        let ket = *self.kets.first()?;
        let insts = self.insts();
        let mut all = [false; 256];
        for (from, _) in self.branches(0, ket)? {
            let Inst::One(first) = *insts.get(from)? else {
                return None;
            };
            if self.wide(first) != Wide::None {
                return None;
            }
            let set = match *insts.get(from + 1)? {
                Inst::One(item) => self.lead_set(item, false)?,
                Inst::Rep { item, min, .. } if min > 0 => self.lead_set(item, true)?,
                _ => return None,
            };
            for (one, on) in all.iter_mut().zip(set) {
                *one |= on;
            }
        }
        Some(all)
    }

    /// Looks at the starts from `from` up to `last` in blocks of 16, by the
    /// ranges of the first unit and of the one after it, when `second` has
    /// any. Goes on at the first start that no whole block covers.
    fn wide_scan(
        &mut self,
        from: Value,
        last: Value,
        list: &[(u8, u8)],
        second: &[(u8, u8)],
        found: Block,
    ) -> Value {
        // Constant vectors load from memory in the loop, which costs less
        // than a register for each of them.
        let mut vector = |byte: u8| {
            let handle = self.em.b.func.dfg.constants.insert(vec![byte; 16].into());
            self.em.b.ins().vconst(I8X16, handle)
        };
        let mut tests = |list: &[(u8, u8)]| -> Vec<_> {
            list.iter()
                .map(|&(lo, hi)| (vector(lo), (hi > lo).then(|| vector(hi - lo))))
                .collect()
        };
        let (firsts, seconds) = (tests(list), tests(second));
        let len = self.em.e.len;
        let last = if seconds.is_empty() {
            last
        } else {
            // The units after a block end before the subject does.
            let two = self.em.b.ins().iconst(I64, 2);
            let room = self.em.b.ins().umax(len, two);
            let room = self.em.b.ins().isub(room, two);
            self.em.b.ins().umin(last, room)
        };
        let (head, body, hit, tail) = (self.with_param(), self.block(), self.block(), self.block());
        self.jump_with(head, from);
        self.at(head);
        let s = self.param(head);
        let end = self.add(s, 15);
        let over = self.cmp(IntCC::UnsignedGreaterThan, end, last);
        self.br(over, tail, body);

        self.at(body);
        let wide = if seconds.is_empty() { 16 } else { 17 };
        self.em.check_inside(s, wide, len);
        let addr = self.em.b.ins().iadd(self.em.e.subject, s);
        let hits = self.block_hits(addr, 0, &firsts);
        let hits = if seconds.is_empty() {
            hits
        } else {
            let next = self.block_hits(addr, 1, &seconds);
            self.em.b.ins().band(hits, next)
        };
        let bits = self.em.b.ins().vhigh_bits(I32, hits);
        let next = self.add(s, 16);
        self.em
            .b
            .ins()
            .brif(bits, hit, &[], head, &[BlockArg::Value(next)]);

        self.at(hit);
        let n = self.em.b.ins().ctz(bits);
        let n = self.em.b.ins().uextend(I64, n);
        let at = self.em.b.ins().iadd(s, n);
        self.jump_with(found, at);
        self.at(tail);
        s
    }

    /// The lanes of the 16 units at `addr + offset` that are in one of the
    /// ranges of `tests`.
    fn block_hits(&mut self, addr: Value, offset: i32, tests: &[(Value, Option<Value>)]) -> Value {
        let units = self
            .em
            .b
            .ins()
            .load(I8X16, MemFlagsData::new().with_notrap(), addr, offset);
        let mut hits = None;
        for &(low, span) in tests {
            let one = match span {
                None => self.cmp(IntCC::Equal, units, low),
                Some(span) => {
                    let above = self.em.b.ins().isub(units, low);
                    self.cmp(IntCC::UnsignedLessThanOrEqual, above, span)
                }
            };
            hits = Some(match hits {
                None => one,
                Some(hits) => self.em.b.ins().bor(hits, one),
            });
        }
        hits.expect("a range")
    }

    /// Looks at the starts up to `last` one by one. Goes on after them with
    /// the value that it returns.
    fn scan(&mut self, from: Value, last: Value, set: Option<&Set>, found: Block) -> Value {
        let (head, look, done) = (self.with_param(), self.block(), self.block());
        self.jump_with(head, from);
        self.at(head);
        let s = self.param(head);
        let over = self.cmp(IntCC::UnsignedGreaterThan, s, last);
        self.br(over, done, look);
        self.at(look);
        match set {
            None => self.jump_with(found, s),
            Some(set) => {
                let unit = self.em.unit(s);
                let ok = self.test_first(set, unit);
                let next = self.add(s, 1);
                self.em.b.ins().brif(
                    ok,
                    found,
                    &[BlockArg::Value(s)],
                    head,
                    &[BlockArg::Value(next)],
                );
            }
        }
        self.at(done);
        s
    }

    fn test_first(&mut self, set: &Set, unit: Value) -> Value {
        if let Some(ok) = self.test_set(set, unit) {
            return ok;
        }
        if let [a, b] = ranges(set)[..] {
            let a = self.in_range(unit, a, true);
            let b = self.in_range(unit, b, true);
            return self.em.b.ins().bor(a, b);
        }
        // The map of the first units is after those of the classes.
        let n = self.em.prog.classes().len();
        self.em.in_map(n, unit)
    }

    /// The instructions of a branch. Returns the block that goes back into
    /// them after a failure behind them.
    fn seq(&mut self, mut i: usize, end: usize, mut fail: Block) -> Option<Block> {
        let mut begins = None;
        while i < end {
            match *self.insts().get(i)? {
                Inst::One(Item::Char(_)) => {
                    let mut text: Vec<u8> = self.insts()[i..end]
                        .iter()
                        .map_while(|inst| match *inst {
                            Inst::One(Item::Char(c)) => Some(c),
                            _ => None,
                        })
                        .collect();
                    if self.apart {
                        let rest = text[1..].iter();
                        let more = rest.take_while(|&&c| self.em.prog.utf() && c & 0xc0 == 0x80);
                        text.truncate(1 + more.count());
                    }
                    self.literal(&text, fail);
                    i += text.len();
                }
                Inst::One(item) => {
                    self.one(item, fail)?;
                    i += 1;
                }
                Inst::Anchor(op) => {
                    self.anchor(op, fail)?;
                    i += 1;
                }
                Inst::WordBoundary(boundary) => {
                    self.word_boundary(boundary, fail);
                    i += 1;
                }
                Inst::Newline { unicode } => {
                    let e = self.get(self.eptr);
                    let end = self.newline(e, unicode, fail);
                    self.set(self.eptr, end);
                    i += 1;
                }
                Inst::Rep {
                    item,
                    mode,
                    min,
                    max,
                } => {
                    fail = self.rep(i, Step::Item(item), mode, min, max, fail)?;
                    i += 1;
                }
                Inst::NewlineRep {
                    unicode,
                    mode,
                    min,
                    max,
                } => {
                    fail = self.rep(i, Step::Newline { unicode }, mode, min, max, fail)?;
                    i += 1;
                }
                // The condition of `(?(DEFINE)...)` is false.
                Inst::Cond { next: NONE } if matches!(self.insts().get(i + 1)?, Inst::Fail) => {
                    i = self.kets.get(i)?.checked_add(1)?;
                }
                Inst::Bra { .. } | Inst::Group { .. } | Inst::Once { .. } | Inst::Cond { .. } => {
                    (fail, i) = self.group(i, Zero::No, fail)?;
                }
                Inst::Fail => {
                    self.jump(fail);
                    // Nothing comes to what follows.
                    let rest = self.block();
                    self.at(rest);
                    i += 1;
                }
                Inst::Call { group } => {
                    self.call_group(group as usize, fail)?;
                    i += 1;
                    // The captures that the call gives back.
                    while let Some(Inst::IsSet(_)) = self.insts().get(i) {
                        i += 1;
                    }
                }
                Inst::BraZero { .. } => (fail, i) = self.group(i + 1, Zero::Last, fail)?,
                Inst::BraMinZero { .. } => (fail, i) = self.group(i + 1, Zero::First, fail)?,
                Inst::SkipZero { after } => i = after as usize,
                Inst::SetStart => {
                    let e = self.get(self.eptr);
                    self.set(self.begin?, e);
                    i += 1;
                }
                Inst::Look { negative, end, .. } => {
                    fail = self.look(i, end as usize, negative, fail)?;
                    i = end as usize + 1;
                }
                Inst::Ref { caps, caseless } => {
                    let (from, to) = self.captured(caps);
                    let none = self.em.int(-1);
                    let ok = self.cmp(IntCC::NotEqual, from, none);
                    self.need(ok, fail);
                    let e = self.get(self.eptr);
                    let end = self.same_text(from, to, e, caseless, fail);
                    self.set(self.eptr, end);
                    i += 1;
                }
                Inst::RefRep {
                    caps,
                    caseless,
                    mode,
                    min,
                    max,
                } => {
                    let step = Step::Text { caps, caseless };
                    fail = self.rep(i, step, mode, min, max, fail)?;
                    i += 1;
                }
                Inst::Behind(count) => {
                    let e = self.get(self.eptr);
                    i += 1;
                    let (p, exact) = self.back(e, self.insts().get(i..end)?, count, fail)?;
                    self.set(self.eptr, p);
                    if exact {
                        self.note_first(p);
                    } else {
                        begins = Some(p);
                    }
                }
                _ => return None,
            }
        }
        if let Some(p) = begins {
            self.note_first(p);
        }
        Some(fail)
    }

    /// The call of a group, which leaves the match to the interpreter. It
    /// fails here without the first character of a group of one branch, as
    /// `(\((?:[^()]|(?1))*\))` calls its group at each closing bracket.
    ///
    /// Adapted from FerricPHP, by Remo Laubacher.
    fn call_group(&mut self, group: usize, fail: Block) -> Option<()> {
        let live = self.live;
        if let (
            Inst::OuterBra { next: NONE } | Inst::Group { next: NONE },
            Some(&Inst::One(item)),
        ) = (*self.insts().get(group)?, self.insts().get(group + 1))
        {
            // The interpreter has a frame for the branch.
            self.count();
            self.one(item, fail)?;
        }
        self.jump(self.bail);
        // Nothing comes to what follows.
        let rest = self.block();
        self.at(rest);
        self.live = live;
        Some(())
    }

    /// The assertion at `at`. When it is true, the code goes on where it
    /// was.
    fn look(&mut self, at: usize, end: usize, negative: bool, fail: Block) -> Option<Block> {
        let e = self.get(self.eptr);
        let keep = self.var();
        self.set(keep, e);
        let kind = if negative { Once::Not } else { Once::Is };
        self.once(at, end, kind, keep, fail)
    }

    /// The assertion or the atomic group at `at`, which starts at `keep`.
    /// The ways back into its branches are gone after its end. Returns the
    /// block that takes its captures back after a failure behind it.
    fn once(
        &mut self,
        at: usize,
        end: usize,
        kind: Once,
        keep: Variable,
        fail: Block,
    ) -> Option<Block> {
        let negative = kind == Once::Not;
        let live = self.live;
        // A branch that a later match does not take can leave its captures.
        let turns = self.has_turns(at + 1, end);
        let sure = self.sure;
        self.sure &= !negative && !turns;
        let caps = match self.sure {
            true => Vec::new(),
            false => self.captures(at + 1, end),
        };
        let (olds, undo) = self.keep_captures(&caps, fail);
        let bad = match (negative, olds.is_empty()) {
            (true, _) => self.block(),
            (false, true) => fail,
            (false, false) => undo,
        };
        let (sp, low) = (self.get(self.sp), self.low);
        // Nothing goes back into it, so its state needs no stack.
        let nested = std::mem::replace(&mut self.nested, false);
        let apart = self.apart;
        self.apart |= negative;
        let branches = self.branches(at, end)?;
        let back = self.body(&branches, Runs::Frames, keep, bad)?;
        self.apart = apart;
        self.nested = nested;
        self.sure = sure;
        let keeps = !negative
            && self.insts()[at + 1..end].iter().any(|inst| {
                matches!(
                    inst,
                    Inst::Ket {
                        kind: OP_KETRMAX | OP_KETRMIN,
                        ..
                    }
                )
            });
        if back != bad && !keeps {
            self.set(self.sp, sp);
        }
        self.low = low;
        if negative {
            self.jump(undo);
            self.at(bad);
            if !olds.is_empty() {
                let sp = self.add(sp, -16 * olds.len() as i64);
                self.set(self.sp, sp);
                self.low -= 2 * olds.len();
            }
            let one_more = self.reads_one_more(at, end)?;
            self.note_last(one_more);
        } else if kind == Once::Is {
            // A match goes on after its end.
            self.note_last(false);
        }
        if kind != Once::Group {
            let e = self.get(keep);
            self.set(self.eptr, e);
        }
        if negative {
            self.live = live;
            return Some(fail);
        }
        // The frames stay below those of what follows. The words of finished
        // iterations tell their number, so these stay too.
        if !keeps {
            return Some(undo);
        }
        self.push(&[sp]);
        let back = self.block();
        self.aside(back, |tries| {
            let [sp] = tries.pop::<1>();
            tries.set(tries.sp, sp);
            tries.jump(undo);
        });
        Some(back)
    }

    /// Whether the assertion at `at` looks at one more unit when it fails.
    /// The interpreter goes past a character before it compares it.
    fn reads_one_more(&self, at: usize, end: usize) -> Option<bool> {
        let reads = |inst: &Inst| matches!(inst, Inst::One(Item::Char(_)));
        Some(!self.em.prog.utf() && self.insts().get(at + 1..end)?.iter().all(reads))
    }

    /// Saves the captures `caps` that can have a value. Returns these and
    /// the block that takes all of `caps` back and goes on at `fail`.
    fn keep_captures(&mut self, caps: &[u16], fail: Block) -> (Vec<u16>, Block) {
        let olds: Vec<u16> = caps.iter().copied().filter(|&c| self.has_old(c)).collect();
        for &cap in &olds {
            let at = 16 * (i32::from(cap) - 1);
            let old = [self.load(self.buf, at), self.load(self.buf, at + 8)];
            self.push(&old);
        }
        if caps.is_empty() {
            return (olds, fail);
        }
        let undo = self.block();
        self.aside(undo, |tries| {
            for &cap in caps.iter().rev() {
                let [s, e] = if olds.contains(&cap) {
                    tries.pop::<2>()
                } else {
                    let none = tries.em.int(-1);
                    [none, none]
                };
                let at = 16 * (i32::from(cap) - 1);
                tries.store(s, tries.buf, at);
                tries.store(e, tries.buf, at + 8);
            }
            tries.jump(fail);
        });
        (olds, undo)
    }

    /// Counts the text from `p` as looked at.
    fn note_first(&mut self, p: Value) {
        if let Some((lo, _)) = self.used {
            let first = self.get(lo);
            let first = self.em.b.ins().umin(first, p);
            self.set(lo, first);
        }
    }

    /// Counts the text up to `eptr` as looked at, or up to one more unit.
    fn note_last(&mut self, one_more: bool) {
        if let Some((_, hi)) = self.used {
            let (last, mut e) = (self.get(hi), self.get(self.eptr));
            if one_more {
                let (next, len) = (self.add(e, 1), self.em.e.len);
                e = self.em.b.ins().umin(next, len);
            }
            let last = self.em.b.ins().umax(last, e);
            self.set(hi, last);
        }
    }

    /// The place `count` characters before `e`, where `items` begin, and
    /// whether that holds for any text or only for that of the items.
    fn back(&mut self, e: Value, items: &[Inst], count: u32, bad: Block) -> Option<(Value, bool)> {
        const MOST: u32 = 64;
        let (mut units, mut bytes) = (0, true);
        for inst in items {
            let (item, times) = match *inst {
                Inst::One(item) => (item, 1),
                Inst::Rep { item, min, max, .. } if min == max => (item, min),
                Inst::Anchor(_) => continue,
                _ => {
                    bytes = false;
                    break;
                }
            };
            units += i64::from(times);
            bytes &= self.wide(item) == Wide::None;
        }
        if !self.em.prog.utf() {
            (units, bytes) = (i64::from(count), true);
        }
        // Characters of one byte, and the bytes of literal ones, are the
        // same when the look goes back by bytes.
        if bytes {
            let ok = self
                .em
                .b
                .ins()
                .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, e, units);
            self.need(ok, bad);
            return Some((self.add(e, -units), !self.em.prog.utf()));
        }
        if count > MOST {
            return None;
        }
        let low = self.em.int(0);
        let mut p = e;
        for _ in 0..count {
            self.need(p, bad);
            let q = self.add(p, -1);
            p = self.char_start(q, low);
        }
        Some((p, true))
    }

    /// The code units right before a match of a pattern that starts with a
    /// lookbehind.
    fn unit_before(&self) -> Option<Vec<(u8, u8)>> {
        let insts = self.insts();
        let (
            Inst::OuterBra { next: NONE },
            Inst::Look {
                negative: false,
                next: NONE,
                end,
            },
            Inst::Behind(1..),
        ) = (*insts.first()?, *insts.get(1)?, *insts.get(2)?)
        else {
            return None;
        };
        // Its choices can take many frames, which a start that is passed
        // would not count.
        if self.has_choice(2, end as usize) {
            return None;
        }
        let Inst::One(item) = *insts.get(end as usize - 1)? else {
            return None;
        };
        let set = self
            .set_of(item, false)
            .filter(|_| self.wide(item) == Wide::None)?;
        Some(ranges(&set)).filter(|list| (1..=4).contains(&list.len()))
    }

    /// Whether a reference or a condition stands before the end of its
    /// group, where a value that an earlier try left would show.
    fn refers_ahead(&self) -> bool {
        let insts = self.insts();
        insts.iter().enumerate().any(|(i, inst)| match *inst {
            Inst::Ref { caps, .. } | Inst::RefRep { caps, .. } | Inst::IsSet(caps) => {
                let captures = self.em.prog.captures(caps);
                (insts[i..].iter())
                    .any(|inst| matches!(inst, Inst::Ket { cap, .. } if captures.contains(cap)))
            }
            _ => false,
        })
    }

    /// The start and the end of the capture of a reference, -1 without a
    /// value.
    fn captured(&mut self, caps: Caps) -> (Value, Value) {
        let prog = self.em.prog;
        let none = self.em.int(-1);
        let mut found = (none, none);
        // The first capture with a value goes over the later ones.
        for (i, &cap) in prog.captures(caps).iter().rev().enumerate() {
            let at = 16 * (i32::from(cap) - 1);
            let (from, to) = (self.load(self.buf, at), self.load(self.buf, at + 8));
            found = if i == 0 {
                (from, to)
            } else {
                let set = self.cmp(IntCC::NotEqual, from, none);
                let ins = self.em.b.ins();
                let first = ins.select(set, from, found.0);
                (first, self.em.b.ins().select(set, to, found.1))
            };
        }
        found
    }

    /// The end of the text from `from` to `to` once more at `e`.
    fn same_text(
        &mut self,
        from: Value,
        to: Value,
        e: Value,
        caseless: bool,
        fail: Block,
    ) -> Value {
        if caseless && self.em.prog.utf() {
            return self.same_chars(from, to, e, fail);
        }
        let len = self.em.e.len;
        let length = self.em.b.ins().isub(to, from);
        let room = self.em.b.ins().isub(len, e);
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, length, room);
        self.need(ok, fail);

        let (units, done) = (self.with_param(), self.block());
        let zero = self.em.int(0);
        if caseless {
            self.jump_with(units, zero);
        } else {
            let words = self.with_param();
            self.jump_with(words, zero);
            self.at(words);
            let k = self.param(words);
            let (word, rest) = (self.block(), self.block());
            let left = self.em.b.ins().isub(length, k);
            let is = (self.em.b.ins()).icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, left, 8);
            self.br(is, word, rest);
            self.at(rest);
            self.jump_with(units, k);
            self.at(word);
            let [a, b] = [from, e].map(|start| {
                let at = self.em.b.ins().iadd(start, k);
                self.em.check_inside(at, 8, self.em.e.true_end);
                let addr = self.em.b.ins().iadd(self.em.e.subject, at);
                let flags = MemFlagsData::new().with_notrap();
                self.em.b.ins().load(I64, flags, addr, 0)
            });
            let ok = self.cmp(IntCC::Equal, a, b);
            self.need(ok, fail);
            let next = self.add(k, 8);
            self.jump_with(words, next);
        }
        self.at(units);
        let k = self.param(units);
        let more = self.block();
        let is = self.cmp(IntCC::Equal, k, length);
        self.br(is, done, more);
        self.at(more);
        let [a, b] = [from, e].map(|start| {
            let at = self.em.b.ins().iadd(start, k);
            let unit = self.em.unit(at);
            match caseless {
                true => self.em.table(LCC_OFFSET, unit),
                false => unit,
            }
        });
        let ok = self.cmp(IntCC::Equal, a, b);
        self.need(ok, fail);
        let next = self.add(k, 1);
        self.jump_with(units, next);
        self.at(done);
        self.em.b.ins().iadd(e, length)
    }

    /// `same_text()` without case in UTF, where the two texts can have other
    /// lengths.
    fn same_chars(&mut self, from: Value, to: Value, e: Value, fail: Block) -> Value {
        let (next, done) = (self.with_param(), self.with_param());
        let q = self.em.b.append_block_param(next, I64);
        let (more, ascii, wide) = (self.block(), self.block(), self.block());
        let go = |tries: &mut Self, p: Value, q: Value| {
            let args = [BlockArg::Value(p), BlockArg::Value(q)];
            tries.em.b.ins().jump(next, &args);
        };
        go(self, from, e);
        self.at(next);
        let p = self.param(next);
        let left = self.cmp(IntCC::UnsignedLessThan, p, to);
        (self.em.b.ins()).brif(left, more, &[], done, &[BlockArg::Value(q)]);
        self.at(more);
        let inside = self.cmp(IntCC::UnsignedLessThan, q, self.em.e.len);
        self.need(inside, fail);
        let units = [p, q].map(|at| self.em.unit(at));
        let both = self.em.b.ins().bor(units[0], units[1]);
        self.br_wide(both, wide, ascii);
        self.at(ascii);
        let [a, b] = units.map(|unit| self.em.table(LCC_OFFSET, unit));
        let ok = self.cmp(IntCC::Equal, a, b);
        self.need(ok, fail);
        let after = [p, q].map(|at| self.add(at, 1));
        go(self, after[0], after[1]);
        self.at(wide);
        let other = self.block();
        let next_units = self.same_two_bytes([p, q], units, other);
        go(self, next_units[0], next_units[1]);
        self.at(other);
        if let Some(comparer) = comparer() {
            let args = [p, q, self.em.e.len].map(|at| self.em.b.ins().iadd(self.em.e.subject, at));
            let lengths = self.call(comparer, args);
            let ok = (self.em.b.ins()).icmp_imm_s(IntCC::NotEqual, lengths, LONG_NO);
            self.need(ok, fail);
            let first = self.em.b.ins().band_imm_u(lengths, 0xff);
            let second = self.em.b.ins().ushr_imm_u(lengths, 8);
            let p = self.em.b.ins().iadd(p, first);
            let q = self.em.b.ins().iadd(q, second);
            go(self, p, q);
        } else {
            self.jump(self.bail);
        }
        self.at(done);
        self.param(done)
    }

    /// The places after one character of two bytes that stands at both
    /// places, where `units` are. Anything else goes to `other`.
    fn same_two_bytes(&mut self, at: [Value; 2], units: [Value; 2], other: Block) -> [Value; 2] {
        let same = self.cmp(IntCC::Equal, units[0], units[1]);
        self.need(same, other);
        let above = self.add(units[0], -0xc2);
        let two = (self.em.b.ins()).icmp_imm_u(IntCC::UnsignedLessThan, above, LONG as i64 - 0xc2);
        self.need(two, other);
        let seconds = at.map(|at| {
            let second = self.add(at, 1);
            let inside = self.cmp(IntCC::UnsignedLessThan, second, self.em.e.len);
            self.need(inside, other);
            second
        });
        let units = seconds.map(|second| self.em.unit(second));
        let same = self.cmp(IntCC::Equal, units[0], units[1]);
        self.need(same, other);
        let bits = self.em.b.ins().band_imm_u(units[0], 0xc0);
        let goes_on = self.is_unit(bits, 0x80);
        self.need(goes_on, other);
        seconds.map(|second| self.add(second, 1))
    }

    /// Goes to the block that it returns when a repeat of a capture takes
    /// nothing and leaves no way back, before the repeat looks at the text.
    fn passes_over(&mut self, caps: Caps, min: u32, fail: Block) -> Block {
        let (over, set, some) = (self.block(), self.block(), self.block());
        let (from, to) = self.captured(caps);
        let none = self.em.int(-1);
        let unset = self.cmp(IntCC::Equal, from, none);
        self.br(unset, if min == 0 { over } else { fail }, set);
        self.at(set);
        let empty = self.cmp(IntCC::Equal, from, to);
        self.br(empty, over, some);
        self.at(some);
        over
    }

    /// A run of characters, compared by words.
    fn literal(&mut self, text: &[u8], fail: Block) {
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let after = self.add(e, text.len() as i64);
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, after, len);
        self.need(ok, fail);
        self.em.check_inside(e, text.len() as i64, len);
        let addr = self.em.b.ins().iadd(self.em.e.subject, e);
        let flags = MemFlagsData::new().with_notrap();
        let mut k = 0;
        while k < text.len() {
            let rest = &text[k..];
            let (size, ty) = match rest.len() {
                8.. => (8, I64),
                4.. => (4, I32),
                2.. => (2, I16),
                _ => (1, I8),
            };
            let mut word = [0u8; 8];
            word[..size].copy_from_slice(&rest[..size]);
            let want = u64::from_le_bytes(word) as i64;
            let ok = if size == 1 {
                let unit = self.em.b.ins().uload8(I64, flags, addr, k as i32);
                self.em.b.ins().icmp_imm_u(IntCC::Equal, unit, want)
            } else {
                let units = self.em.b.ins().load(ty, flags, addr, k as i32);
                if size == 8 {
                    let want = self.em.int(want);
                    self.cmp(IntCC::Equal, units, want)
                } else {
                    self.em.b.ins().icmp_imm_u(IntCC::Equal, units, want)
                }
            };
            self.need(ok, fail);
            k += size;
        }
        self.set(self.eptr, after);
    }

    fn one(&mut self, item: Item, fail: Block) -> Option<()> {
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let ok = self.cmp(IntCC::UnsignedLessThan, e, len);
        self.need(ok, fail);
        let wide = self.wide(item);
        if wide != Wide::None {
            let next = self.pass(item, e, false, fail)?;
            self.set(self.eptr, next);
            return Some(());
        }
        if item != Item::AllAny {
            let unit = self.em.unit(e);
            let ok = self.test(item, unit, e, false)?;
            self.need(ok, fail);
        }
        let e = self.add(e, 1);
        self.set(self.eptr, e);
        Some(())
    }

    /// The end of the newline sequence of `\R` at `e`, which takes a CR and
    /// the LF after it together.
    fn newline(&mut self, e: Value, unicode: bool, fail: Block) -> Value {
        let len = self.em.e.len;
        let inside = self.cmp(IntCC::UnsignedLessThan, e, len);
        self.need(inside, fail);
        let unit = self.em.unit(e);
        let one = self.add(e, 1);
        let (cr, other, done) = (self.block(), self.block(), self.with_param());
        let is_cr = self.is_unit(unit, 0x0d);
        self.br(is_cr, cr, other);

        self.at(cr);
        let more = self.block();
        let inside = self.cmp(IntCC::UnsignedLessThan, one, len);
        (self.em.b.ins()).brif(inside, more, &[], done, &[BlockArg::Value(one)]);
        self.at(more);
        let next = self.em.unit(one);
        let is_lf = self.is_unit(next, 0x0a);
        let lf = self.em.b.ins().uextend(I64, is_lf);
        let end = self.em.b.ins().iadd(one, lf);
        self.jump_with(done, end);

        self.at(other);
        let utf = self.em.prog.utf();
        let mut ok = self.is_unit(unit, 0x0a);
        if unicode {
            // LF, VT and FF, and NEL when it is one unit.
            let from_lf = self.add(unit, -0x0a);
            ok = (self.em.b.ins()).icmp_imm_u(IntCC::UnsignedLessThanOrEqual, from_lf, 2);
            if !utf {
                let nel = self.is_unit(unit, 0x85);
                ok = self.em.b.ins().bor(ok, nel);
            }
        }
        let long = if utf { self.block() } else { fail };
        (self.em.b.ins()).brif(ok, done, &[BlockArg::Value(one)], long, &[]);
        if utf {
            self.at(long);
            let end = self.wide_newline(e, unit, unicode, fail);
            self.jump_with(done, end);
        }
        self.at(done);
        self.param(done)
    }

    /// The end of the newline of more than one unit that starts with `unit`
    /// at `e` in UTF. The interpreter also takes a broken character for a
    /// newline when its bits have the value of one, so these are left to it.
    fn wide_newline(&mut self, e: Value, unit: Value, unicode: bool, fail: Block) -> Value {
        let (wide, rest, two) = (self.block(), self.block(), self.block());
        let (three, over, ends) = (self.block(), self.block(), self.with_param());
        self.br_wide(unit, wide, fail);
        self.at(wide);
        // A unit that starts no character, or one that needs one unit less.
        let ok = (self.em.b.ins()).icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, 0xc2);
        self.need(ok, self.bail);
        let is = self.is_unit(unit, 0xc2);
        self.br(is, if unicode { two } else { fail }, rest);

        // NEL is C2 85.
        self.at(two);
        let end = self.units_after(e, 1);
        let second = self.add(e, 1);
        let second = self.em.unit(second);
        let bits = self.em.b.ins().band_imm_u(second, 0x3f);
        let is = self.is_unit(bits, 0x05);
        self.need(is, fail);
        let is = self.is_unit(second, 0x85);
        self.need(is, self.bail);
        self.jump_with(ends, end);

        self.at(rest);
        let is = self.is_unit(unit, 0xe2);
        self.br(is, if unicode { three } else { fail }, over);

        // U+2028 and U+2029 are E2 80 A8 and E2 80 A9.
        self.at(three);
        let end = self.units_after(e, 2);
        let [second, third] = [1, 2].map(|k| {
            let at = self.add(e, k);
            self.em.unit(at)
        });
        let bits = self.em.b.ins().band_imm_u(second, 0x3f);
        let is = self.is_unit(bits, 0);
        self.need(is, fail);
        let third = self.em.b.ins().bor_imm_u(third, 1);
        let bits = self.em.b.ins().band_imm_u(third, 0x3f);
        let is = self.is_unit(bits, 0x29);
        self.need(is, fail);
        let is = self.is_unit(second, 0x80);
        self.need(is, self.bail);
        let is = self.is_unit(third, 0xa9);
        self.need(is, self.bail);
        self.jump_with(ends, end);

        // The other characters have the value of a newline only when they are
        // longer than they need to be, after E0, F0 or a unit from F8 on.
        self.at(over);
        let e0 = self.is_unit(unit, 0xe0);
        let f0 = self.is_unit(unit, 0xf0);
        let f8 = (self.em.b.ins()).icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, 0xf8);
        let four = self.em.b.ins().bor(f0, f8);
        let any = self.em.b.ins().bor(e0, four);
        self.need(any, fail);
        self.units_after(e, 1);
        let second = self.add(e, 1);
        let second = self.em.unit(second);
        let bits = self.em.b.ins().band_imm_u(second, 0x30);
        let is = self.is_unit(bits, 0);
        self.br(is, self.bail, fail);
        self.at(ends);
        self.param(ends)
    }

    /// The end of what a repeat takes at `p`.
    fn take(&mut self, step: Step, p: Value, fail: Block) -> Option<Value> {
        match step {
            Step::Item(item) => self.pass(item, p, true, fail),
            Step::Newline { unicode } => Some(self.newline(p, unicode, fail)),
            Step::Text { caps, caseless } => {
                let (from, to) = self.captured(caps);
                Some(self.same_text(from, to, p, caseless, fail))
            }
        }
    }

    /// The place before the last thing that a repeat took, which ends at
    /// `now`, in a run that starts at `low`.
    fn give_back(&mut self, step: Step, now: Value, low: Value) -> Value {
        let last = self.add(now, -1);
        let unicode = match step {
            Step::Item(item) if self.wide(item) == Wide::None => return last,
            Step::Item(_) => return self.char_start(last, low),
            Step::Newline { unicode } => unicode,
            Step::Text { caps, caseless } => {
                let (from, to) = self.captured(caps);
                if caseless && self.em.prog.utf() {
                    // The last text can have another length than the capture,
                    // but it has as many characters.
                    let (back, more, done) = (self.with_param(), self.block(), self.block());
                    let q = self.em.b.append_block_param(back, I64);
                    let go = |tries: &mut Self, p: Value, q: Value| {
                        let args = [BlockArg::Value(p), BlockArg::Value(q)];
                        tries.em.b.ins().jump(back, &args);
                    };
                    go(self, to, now);
                    self.at(back);
                    let p = self.param(back);
                    let left = self.cmp(IntCC::UnsignedGreaterThan, p, from);
                    self.br(left, more, done);
                    self.at(more);
                    let last = [p, q].map(|at| self.add(at, -1));
                    let before = self.char_start(last[0], from);
                    let start = self.char_start(last[1], low);
                    go(self, before, start);
                    self.at(done);
                    return q;
                }
                let length = self.em.b.ins().isub(to, from);
                return self.em.b.ins().isub(now, length);
            }
        };
        let last = if unicode && self.em.prog.utf() {
            self.char_start(last, low)
        } else {
            last
        };
        // A CRLF is given back as a whole.
        let (look, done) = (self.block(), self.with_param());
        let inside = self.cmp(IntCC::UnsignedGreaterThan, last, low);
        (self.em.b.ins()).brif(inside, look, &[], done, &[BlockArg::Value(last)]);
        self.at(look);
        let before = self.add(last, -1);
        let (unit, unit_before) = (self.em.unit(last), self.em.unit(before));
        let is_lf = self.is_unit(unit, 0x0a);
        let is_cr = self.is_unit(unit_before, 0x0d);
        let both = self.em.b.ins().band(is_lf, is_cr);
        let both = self.em.b.ins().uextend(I64, both);
        let start = self.em.b.ins().isub(last, both);
        self.jump_with(done, start);
        self.at(done);
        self.param(done)
    }

    fn is_unit(&mut self, unit: Value, c: u8) -> Value {
        (self.em.b.ins()).icmp_imm_u(IntCC::Equal, unit, i64::from(c))
    }

    /// The place after the unit at `p` and the `n` units behind it. A
    /// character that the end of the subject breaks goes to the interpreter.
    fn units_after(&mut self, p: Value, n: i64) -> Value {
        let last = self.add(p, n);
        let inside = self.cmp(IntCC::UnsignedLessThan, last, self.em.e.len);
        self.need(inside, self.bail);
        self.add(last, 1)
    }

    /// What an item does with the characters from 128 on. In a pattern
    /// without UTF each unit is a character, which every item knows.
    fn wide(&self, item: Item) -> Wide {
        match self.em.prog.utf() {
            true => self.em.prog.wide(item),
            false => Wide::None,
        }
    }

    /// The code units that a character of an item can start with.
    fn lead_set(&self, item: Item, repeated: bool) -> Option<Set> {
        let mut set = self.set_of(item, repeated)?;
        if let Some(n) = self.characters(item) {
            // Each unit in front starts 64 characters.
            let maps = self.em.prog.classes().get(n..)?;
            for (unit, on) in set.iter_mut().enumerate().take(LONG).skip(0xc2) {
                let c = (unit & 0x1f) << 6;
                let map = maps.get(c / 256)?;
                *on = map[c % 256 / 8..][..8].iter().any(|&bits| bits != 0);
            }
            set[LONG..].fill(true);
        }
        Some(set)
    }

    /// The maps of the characters of an item that is `Wide::Ask`.
    fn characters(&self, item: Item) -> Option<usize> {
        self.em.prog.characters(item).filter(|_| self.em.prog.utf())
    }

    /// The place after the character at `p`, inside the subject, when the
    /// item matches it.
    fn pass(&mut self, item: Item, p: Value, repeated: bool, fail: Block) -> Option<Value> {
        let wide = self.wide(item);
        if item == Item::AllAny && wide == Wide::None {
            return Some(self.add(p, 1));
        }
        let unit = self.em.unit(p);
        let Some(n) = self.characters(item) else {
            if item != Item::AllAny {
                let ok = self.test(item, unit, p, repeated)?;
                self.need(ok, fail);
            }
            return Some(match wide {
                Wide::All => self.after_char(p, unit),
                _ => self.add(p, 1),
            });
        };
        let (low, high, done) = (self.block(), self.block(), self.with_param());
        self.br_wide(unit, high, low);
        self.at(low);
        let ok = self.test(item, unit, p, repeated)?;
        self.need(ok, fail);
        let next = self.add(p, 1);
        self.jump_with(done, next);
        self.at(high);
        let long = self.block();
        let c = self.two_bytes(p, unit, long);
        let ok = self.em.in_map(n, c);
        self.need(ok, fail);
        let next = self.add(p, 2);
        self.jump_with(done, next);
        let len = self.long(item, p, unit, long);
        let ok = self.em.b.ins().icmp_imm_s(IntCC::NotEqual, len, LONG_NO);
        self.need(ok, fail);
        let next = self.em.b.ins().iadd(p, len);
        self.jump_with(done, next);
        self.at(done);
        Some(self.param(done))
    }

    /// Whether `unit` is of a character from 128 on.
    fn br_wide(&mut self, unit: Value, high: Block, low: Block) {
        let is = self
            .em
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, 0x80);
        self.br(is, high, low);
    }

    /// The character of two bytes that starts with `unit` at `p`. Any other
    /// unit from 128 on goes to `long`. A broken character, which only a
    /// subject without a check has, is left to the interpreter.
    fn two_bytes(&mut self, p: Value, unit: Value, long: Block) -> Value {
        let above = self.add(unit, -0xc2);
        let two = self
            .em
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedLessThan, above, LONG as i64 - 0xc2);
        self.need(two, long);
        let second = self.add(p, 1);
        let inside = self.cmp(IntCC::UnsignedLessThan, second, self.em.e.len);
        self.need(inside, self.bail);
        let tail = self.em.unit(second);
        let tail = self.em.b.ins().band_imm_u(tail, 0x3f);
        let head = self.em.b.ins().band_imm_u(unit, 0x1f);
        let head = self.em.b.ins().ishl_imm_u(head, 6);
        self.em.b.ins().bor(head, tail)
    }

    /// Asks Rust in the block `long` for the character of more than two bytes
    /// at `p`, and gives its length, or `LONG_NO` when the item does not match
    /// it.
    fn long(&mut self, item: Item, p: Value, unit: Value, long: Block) -> Value {
        self.em.b.set_cold_block(long);
        self.at(long);
        let ask = self.em.prog.ask(item).filter(|_| !self.long_bails);
        let ask = ask.map(|ask| Arc::as_ptr(ask).expose_provenance());
        let Some((ask, asker)) = ask.zip(asker()) else {
            self.jump(self.bail);
            // Nothing comes here.
            let dead = self.block();
            self.at(dead);
            return self.em.int(LONG_NO);
        };
        let is = (self.em.b.ins()).icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, LONG as i64);
        self.need(is, self.bail);
        let ask = self.em.int(ask as i64);
        let addr = self.em.b.ins().iadd(self.em.e.subject, p);
        let left = self.em.b.ins().isub(self.em.e.len, p);
        self.call(asker, [ask, addr, left])
    }

    /// The answer of `asker()` or `comparer()`. A broken character is left to
    /// the interpreter.
    fn call(&mut self, callee: i64, [a, b, c]: [Value; 3]) -> Value {
        let (sig, slot) = *self.long_sig.get_or_insert_with(|| {
            let mut sig = Signature::new(CallConv::PreserveAll);
            sig.params.extend([AbiParam::new(I64); 4]);
            let slot = StackSlotData::new(StackSlotKind::ExplicitSlot, 8, 3);
            let slot = self.em.b.create_sized_stack_slot(slot);
            (self.em.b.import_signature(sig), slot)
        });
        let callee = self.em.int(callee);
        let out = self.em.b.ins().stack_addr(I64, slot, 0);
        (self.em.b.ins()).call_indirect(sig, callee, &[a, b, c, out]);
        let answer = self.load(out, 0);
        let ok = (self.em.b.ins()).icmp_imm_s(IntCC::NotEqual, answer, LONG_BROKEN);
        self.need(ok, self.bail);
        answer
    }

    /// The place after the character that starts with `unit` at `e`.
    fn after_char(&mut self, e: Value, unit: Value) -> Value {
        let (cold, done) = (self.block(), self.with_param());
        let one = self.add(e, 1);
        let high = self
            .em
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, 0xc0);
        self.em
            .b
            .ins()
            .brif(high, cold, &[], done, &[BlockArg::Value(one)]);
        self.em.b.set_cold_block(cold);
        self.at(cold);
        let three = self
            .em
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, 0xe0);
        let four = self
            .em
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedGreaterThanOrEqual, unit, 0xf0);
        let three = self.em.b.ins().uextend(I64, three);
        let four = self.em.b.ins().uextend(I64, four);
        let next = self.add(e, 2);
        let next = self.em.b.ins().iadd(next, three);
        let next = self.em.b.ins().iadd(next, four);
        // A character that the end cuts off, which the check rules out.
        let next = self.em.b.ins().umin(next, self.em.e.len);
        self.jump_with(done, next);
        self.at(done);
        self.param(done)
    }

    /// The start of the character with the byte at `now`, not below `low`.
    fn char_start(&mut self, now: Value, low: Value) -> Value {
        let (head, look, done) = (self.with_param(), self.block(), self.with_param());
        self.jump_with(head, now);
        self.at(head);
        let p = self.param(head);
        let inside = self.cmp(IntCC::UnsignedGreaterThan, p, low);
        self.em
            .b
            .ins()
            .brif(inside, look, &[], done, &[BlockArg::Value(p)]);
        self.at(look);
        let unit = self.em.unit(p);
        let bits = self.em.b.ins().band_imm_u(unit, 0xc0);
        let inner = self.em.b.ins().icmp_imm_u(IntCC::Equal, bits, 0x80);
        let before = self.add(p, -1);
        self.em.b.ins().brif(
            inner,
            head,
            &[BlockArg::Value(before)],
            done,
            &[BlockArg::Value(p)],
        );
        self.at(done);
        self.param(done)
    }

    fn anchor(&mut self, op: u8, fail: Block) -> Option<()> {
        let (shim, next) = (self.with_param(), self.block());
        self.em.fail = shim;
        // Loaded here, as the values of the entry would keep registers.
        let e = &self.em.e;
        let entry = (e.flags, e.true_end, e.start_offset);
        self.em.e.flags = self.em.ctx_load(off::FLAGS);
        self.em.e.true_end = self.em.ctx_load(off::TRUE_END);
        self.em.e.start_offset = self.em.ctx_load(off::START_OFFSET);
        self.em.anchor(op, next)?;
        let e = &mut self.em.e;
        (e.flags, e.true_end, e.start_offset) = entry;
        self.at(shim);
        self.jump(fail);
        self.at(next);
        Some(())
    }

    fn word_boundary(&mut self, boundary: bool, fail: Block) {
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let zero = self.em.int(0);
        let (behind, here) = (self.block(), self.with_param());
        self.em
            .b
            .ins()
            .brif(e, behind, &[], here, &[BlockArg::Value(zero)]);
        self.at(behind);
        let mut p = self.add(e, -1);
        if self.em.prog.utf() && (self.used.is_some() || self.em.prog.edges().is_some()) {
            p = self.char_start(p, zero);
        }
        // `pcre2_match.c`, OP_WORD_BOUNDARY notes the units it looks at.
        let bit = self.word_bit(p);
        if self.used.is_some() {
            self.note_first(p);
        }
        self.jump_with(here, bit);
        self.at(here);
        let before = self.param(here);
        let (look, done) = (self.block(), self.with_param());
        let inside = self.cmp(IntCC::UnsignedLessThan, e, len);
        self.em
            .b
            .ins()
            .brif(inside, look, &[], done, &[BlockArg::Value(zero)]);
        self.at(look);
        let bit = self.word_bit(e);
        if let Some((_, hi)) = self.used {
            let after = if self.em.prog.utf() {
                let unit = self.em.unit(e);
                self.after_char(e, unit)
            } else {
                self.add(e, 1)
            };
            let last = self.get(hi);
            let last = self.em.b.ins().umax(last, after);
            self.set(hi, last);
        }
        self.jump_with(done, bit);
        self.at(done);
        let now = self.param(done);
        let cc = if boundary {
            IntCC::NotEqual
        } else {
            IntCC::Equal
        };
        let ok = self.cmp(cc, before, now);
        self.need(ok, fail);
    }

    fn word_bit(&mut self, at: Value) -> Value {
        let unit = self.em.unit(at);
        let edges = self.em.prog.edges();
        let maps = edges.and_then(|item| Some((item, self.characters(item)?)));
        let Some((item, n)) = maps else {
            return self.word_type(unit);
        };
        let (low, high, done) = (self.block(), self.block(), self.with_param());
        self.br_wide(unit, high, low);
        self.at(low);
        let bit = self.word_type(unit);
        self.jump_with(done, bit);
        self.at(high);
        let long = self.block();
        let c = self.two_bytes(at, unit, long);
        let is = self.em.in_map(n, c);
        let (yes, no) = (self.em.int(i64::from(CTYPE_WORD)), self.em.int(0));
        let bit = self.em.b.ins().select(is, yes, no);
        self.jump_with(done, bit);
        let len = self.long(item, at, unit, long);
        let is = self.em.b.ins().icmp_imm_s(IntCC::NotEqual, len, LONG_NO);
        let (yes, no) = (self.em.int(i64::from(CTYPE_WORD)), self.em.int(0));
        let bit = self.em.b.ins().select(is, yes, no);
        self.jump_with(done, bit);
        self.at(done);
        self.param(done)
    }

    /// The bit of words in the type of a code unit.
    fn word_type(&mut self, unit: Value) -> Value {
        let types = self.em.table(CTYPES_OFFSET, unit);
        self.em.b.ins().band_imm_u(types, i64::from(CTYPE_WORD))
    }

    /// The code units that an item takes. `None` for a dot with a newline
    /// of several units.
    fn set_of(&self, item: Item, repeated: bool) -> Option<Set> {
        let t = self.tables;
        let (lcc, fcc) = (&t[LCC_OFFSET..], &t[FCC_OFFSET..]);
        let classes = self.em.prog.classes();
        let mut set = [false; 256];
        for (c, on) in set.iter_mut().enumerate() {
            let u = c as u8;
            *on = match item {
                Item::Char(x) => u == x,
                Item::CharI(x) if repeated => u == x || u == fcc[usize::from(x)],
                Item::CharI(x) => lcc[c] == lcc[usize::from(x)],
                Item::Not(x) => u != x,
                Item::NotI(x) => u != x && u != fcc[usize::from(x)],
                Item::Any => match self.em.newline {
                    Newline::One(n) => u != n,
                    _ => return None,
                },
                Item::AllAny => true,
                Item::Ctype(bit, want) => (t[CTYPES_OFFSET + c] & bit != 0) == want,
                Item::Class(n) => classes.get(usize::from(n))?[c / 8] >> (c % 8) & 1 != 0,
            };
        }
        Some(set)
    }

    fn in_range(&mut self, unit: Value, (lo, hi): (u8, u8), inside: bool) -> Value {
        let (low, high) = (i64::from(lo), i64::from(hi));
        let below = if inside {
            IntCC::UnsignedLessThanOrEqual
        } else {
            IntCC::UnsignedGreaterThan
        };
        if lo == hi {
            let cc = if inside {
                IntCC::Equal
            } else {
                IntCC::NotEqual
            };
            self.em.b.ins().icmp_imm_u(cc, unit, low)
        } else if lo == 0 {
            self.em.b.ins().icmp_imm_u(below, unit, high)
        } else if hi == 255 {
            let cc = if inside {
                IntCC::UnsignedGreaterThanOrEqual
            } else {
                IntCC::UnsignedLessThan
            };
            self.em.b.ins().icmp_imm_u(cc, unit, low)
        } else {
            let above = self.add(unit, -low);
            self.em.b.ins().icmp_imm_u(below, above, high - low)
        }
    }

    /// A test of a set with one comparison. A bit that is set first joins
    /// the two cases of letters.
    fn test_set(&mut self, set: &Set, unit: Value) -> Option<Value> {
        let list = ranges(set);
        match list[..] {
            [] => return Some(self.em.b.ins().iconst(I8, 0)),
            [(0, 255)] => return Some(self.em.b.ins().iconst(I8, 1)),
            [one] => return Some(self.in_range(unit, one, true)),
            _ => {}
        }
        let other: Set = std::array::from_fn(|c| !set[c]);
        if let [one] = ranges(&other)[..] {
            return Some(self.in_range(unit, one, false));
        }
        for shift in [5u8, 0, 1, 2, 3, 4, 6, 7] {
            let bit = 1u8 << shift;
            let mut with = (0..=255u8).filter(|&c| set[usize::from(c)] && c & bit != 0);
            let Some(lo) = with.next() else { continue };
            let hi = with.next_back().unwrap_or(lo);
            if (0..=255u8).all(|c| set[usize::from(c)] == (lo..=hi).contains(&(c | bit))) {
                let joined = self.em.b.ins().bor_imm_u(unit, i64::from(bit));
                return Some(self.in_range(joined, (lo, hi), true));
            }
        }
        None
    }

    fn test(&mut self, item: Item, unit: Value, eptr: Value, repeated: bool) -> Option<Value> {
        if let Some(set) = self.set_of(item, repeated) {
            if let Some(ok) = self.test_set(&set, unit) {
                return Some(ok);
            }
            if !matches!(item, Item::Ctype(..)) {
                if let [a, b] = ranges(&set)[..] {
                    let a = self.in_range(unit, a, true);
                    let b = self.in_range(unit, b, true);
                    return Some(self.em.b.ins().bor(a, b));
                }
            }
        }
        self.em.test_one(item, unit, eptr)
    }

    /// The least count of a repeat.
    fn least(&mut self, step: Step, min: u32, fail: Block) -> Option<()> {
        if min == 0 {
            return Some(());
        }
        let item = match step {
            Step::Item(item) if self.wide(item) == Wide::None => item,
            Step::Item(item) => return self.times(min, 4, |s| s.one(item, fail)),
            Step::Newline { .. } | Step::Text { .. } => {
                return self.times(min, 2, |s| {
                    let e = s.get(s.eptr);
                    let end = s.take(step, e, fail)?;
                    s.set(s.eptr, end);
                    Some(())
                });
            }
        };
        let (e, len) = (self.get(self.eptr), self.em.e.len);
        let after = self.add(e, i64::from(min));
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, after, len);
        self.need(ok, fail);
        if item == Item::AllAny {
        } else if min <= 8 {
            for k in 0..min {
                let p = self.add(e, i64::from(k));
                let unit = self.em.unit(p);
                let ok = self.test(item, unit, p, true)?;
                self.need(ok, fail);
            }
        } else {
            let (head, look, done) = (self.with_param(), self.block(), self.block());
            self.jump_with(head, e);
            self.at(head);
            let p = self.param(head);
            let over = self.cmp(IntCC::Equal, p, after);
            self.br(over, done, look);
            self.at(look);
            let unit = self.em.unit(p);
            let ok = self.test(item, unit, p, true)?;
            let next = self.add(p, 1);
            self.em
                .b
                .ins()
                .brif(ok, head, &[BlockArg::Value(next)], fail, &[]);
            self.at(done);
        }
        self.set(self.eptr, after);
        Some(())
    }

    /// Writes code that runs `count` times, in a loop when that is more
    /// than `flat`.
    fn times(
        &mut self,
        count: u32,
        flat: u32,
        mut write: impl FnMut(&mut Self) -> Option<()>,
    ) -> Option<()> {
        if count <= flat {
            return (0..count).try_for_each(|_| write(self));
        }
        let (head, look, done) = (self.with_param(), self.block(), self.block());
        let zero = self.em.int(0);
        self.jump_with(head, zero);
        self.at(head);
        let k = self.param(head);
        let over = (self.em.b.ins()).icmp_imm_u(IntCC::Equal, k, i64::from(count));
        self.br(over, done, look);
        self.at(look);
        write(self)?;
        let next = self.add(k, 1);
        self.jump_with(head, next);
        self.at(done);
        Some(())
    }

    /// The end of the run of a repeat up to `stop`, of `most` steps at most
    /// when their number is not that of the units.
    fn run(&mut self, step: Step, from: Value, stop: Value, most: Option<Value>) -> Option<Value> {
        let (head, look, done) = (self.with_param(), self.block(), self.block());
        let mut args = vec![BlockArg::Value(from)];
        let left = most.map(|most| {
            args.push(BlockArg::Value(most));
            self.em.b.append_block_param(head, I64)
        });
        self.em.b.ins().jump(head, &args);
        self.at(head);
        let p = self.param(head);
        let inside = self.cmp(IntCC::UnsignedLessThan, p, stop);
        self.br(inside, look, done);
        self.at(look);
        let item = match step {
            Step::Item(item) if left.is_none() && self.wide(item) != Wide::Ask => item,
            _ => {
                if let Some(left) = left {
                    self.need(left, done);
                }
                let next = self.take(step, p, done)?;
                let mut args = vec![BlockArg::Value(next)];
                if let Some(left) = left {
                    args.push(BlockArg::Value(self.add(left, -1)));
                }
                self.em.b.ins().jump(head, &args);
                self.at(done);
                return Some(p);
            }
        };
        // Each byte of a wide character is in the set of an item that has
        // them all.
        let unit = self.em.unit(p);
        let ok = self.test(item, unit, p, true)?;
        let next = self.add(p, 1);
        self.em
            .b
            .ins()
            .brif(ok, head, &[BlockArg::Value(next)], done, &[]);
        self.at(done);
        Some(p)
    }

    /// A failed try rules out the starts inside the run that it began with.
    fn note_run(&mut self, end: Value) {
        let done = if self.one_branch {
            end
        } else {
            // Another branch can match right after the run. A branch before
            // this one may have ruled out more starts.
            let before = self.add(end, -1);
            let skip = self.get(self.skip);
            self.em.b.ins().smax(before, skip)
        };
        self.set(self.skip, done);
    }

    fn rep(
        &mut self,
        i: usize,
        step: Step,
        mode: RepMode,
        min: u32,
        max: u32,
        fail: Block,
    ) -> Option<Block> {
        let over = match step {
            Step::Text { caps, .. } => Some(self.passes_over(caps, min, fail)),
            _ => None,
        };
        self.least(step, min, fail)?;
        if min == max {
            self.join(over);
            return Some(fail);
        }
        let lead = self.leads.contains(&i);
        let (from, len) = (self.get(self.eptr), self.em.e.len);
        // The run can have wide characters, newline sequences or texts, which
        // are given back whole.
        let whole = match step {
            Step::Item(item) => self.wide(item) != Wide::None,
            Step::Newline { .. } | Step::Text { .. } => true,
        };
        let most = (whole && max != UNLIMITED).then(|| self.em.int(i64::from(max - min)));
        let stop = if max == UNLIMITED || whole {
            len
        } else {
            let most = self.add(from, i64::from(max - min));
            self.em.b.ins().umin(most, len)
        };
        if mode == RepMode::Min {
            return self.lazy(step, from, stop, most, lead, over, fail);
        }
        let end = if matches!(step, Step::Item(Item::AllAny)) && most.is_none() {
            stop
        } else {
            self.run(step, from, stop, most)?
        };
        if lead {
            self.note_run(end);
        }
        self.set(self.eptr, end);
        if mode == RepMode::Possessive {
            self.join(over);
            return Some(fail);
        }
        let nested = self.nested;
        let (lo, cur) = (self.var(), self.var());
        let (after, back, more) = (self.block(), self.block(), self.block());
        if let Some(over) = over {
            self.aside(over, |tries| {
                let e = tries.get(tries.eptr);
                tries.keep_apart([lo, cur], [e, e]);
                tries.jump(after);
            });
        }
        self.keep([lo, cur], [from, end]);
        self.count();
        self.jump(after);
        self.at(back);
        if nested {
            let sp = self.get(self.sp);
            let (low, now) = (self.load(sp, -16), self.load(sp, -8));
            let none = self.block();
            let is = self.cmp(IntCC::Equal, now, low);
            self.br(is, none, more);
            self.at(none);
            let under = self.add(sp, -16);
            self.set(self.sp, under);
            self.jump(fail);
            self.at(more);
            let now = self.give_back(step, now, low);
            self.store(now, sp, -8);
            self.set(self.eptr, now);
        } else {
            let (low, now) = (self.get(lo), self.get(cur));
            let is = self.cmp(IntCC::Equal, now, low);
            self.br(is, fail, more);
            self.at(more);
            let now = match (step, self.insts().get(i + 1)) {
                (Step::Item(_), Some(&Inst::One(next))) if next != Item::AllAny => {
                    let now = self.add(now, -1);
                    let now = if whole && self.wide(next) != Wide::None {
                        self.char_start(now, low)
                    } else {
                        now
                    };
                    self.back_to(next, now, low, whole, fail)?
                }
                _ => self.give_back(step, now, low),
            };
            self.set(cur, now);
            self.set(self.eptr, now);
        }
        self.live -= 1;
        self.count();
        self.jump(after);
        self.at(after);
        Some(back)
    }

    /// Goes on where the code that goes to `over` does.
    fn join(&mut self, over: Option<Block>) {
        if let Some(over) = over {
            self.jump(over);
            self.at(over);
        }
    }

    /// Keeps the two words of a repeat for the way back.
    fn keep(&mut self, vars: [Variable; 2], words: [Value; 2]) {
        if self.nested {
            self.push(&words);
        } else {
            for (var, word) in vars.into_iter().zip(words) {
                self.set(var, word);
            }
        }
    }

    /// `keep()` on a path that joins one with the same words on the stack.
    fn keep_apart(&mut self, vars: [Variable; 2], words: [Value; 2]) {
        let low = self.low;
        self.keep(vars, words);
        self.low = low;
    }

    /// Gives back the characters of a repeat from `now` down to `low` until
    /// the one that the item after the repeat matches, as `rep()` does with
    /// the rest of the pattern, which fails at once at the others. Each one
    /// given back counts as a frame.
    fn back_to(
        &mut self,
        next: Item,
        now: Value,
        low: Value,
        whole: bool,
        fail: Block,
    ) -> Option<Value> {
        let (head, step, found) = (self.with_param(), self.block(), self.block());
        self.jump_with(head, now);
        self.at(head);
        let p = self.param(head);
        let wide = self.wide(next);
        if wide == Wide::Ask {
            self.pass(next, p, false, step)?;
            self.jump(found);
        } else {
            let unit = self.em.unit(p);
            let ok = self.test(next, unit, p, false)?;
            self.br(ok, found, step);
        }
        self.at(step);
        self.live -= 1;
        self.count();
        let is = self.cmp(IntCC::Equal, p, low);
        let on = self.block();
        self.br(is, fail, on);
        self.at(on);
        let lower = self.add(p, -1);
        let lower = if whole && wide != Wide::None {
            self.char_start(lower, low)
        } else {
            lower
        };
        self.jump_with(head, lower);
        self.at(found);
        Some(p)
    }

    #[allow(clippy::too_many_arguments)]
    fn lazy(
        &mut self,
        step: Step,
        from: Value,
        stop: Value,
        most: Option<Value>,
        lead: bool,
        over: Option<Block>,
        fail: Block,
    ) -> Option<Block> {
        let nested = self.nested;
        let counted = most.is_some();
        // The end of the run, or the steps that are left of it.
        let stop = most.unwrap_or(stop);
        let (cur, top) = (self.var(), self.var());
        let (after, back, look, none) = (self.block(), self.block(), self.block(), self.block());
        if let Some(over) = over {
            self.aside(over, |tries| {
                // No step is left.
                let e = tries.get(tries.eptr);
                let stop = if counted { tries.em.int(0) } else { e };
                tries.keep_apart([top, cur], [stop, e]);
                tries.jump(after);
            });
        }
        self.keep([top, cur], [stop, from]);
        self.count();
        self.jump(after);
        self.at(back);
        let (now, stop) = if nested {
            let sp = self.get(self.sp);
            (self.load(sp, -8), self.load(sp, -16))
        } else {
            (self.get(cur), self.get(top))
        };
        let end = if counted { self.em.e.len } else { stop };
        let inside = self.cmp(IntCC::UnsignedLessThan, now, end);
        self.br(inside, look, none);
        self.at(look);
        if counted {
            self.need(stop, none);
        }
        let next = self.take(step, now, none)?;
        let left = counted.then(|| self.add(stop, -1));
        if nested {
            let sp = self.get(self.sp);
            self.store(next, sp, -8);
            if let Some(left) = left {
                self.store(left, sp, -16);
            }
        } else {
            self.set(cur, next);
            if let Some(left) = left {
                self.set(top, left);
            }
        }
        self.live -= 1;
        self.count();
        self.set(self.eptr, next);
        self.jump(after);
        self.at(none);
        if lead {
            self.note_run(now);
        }
        if nested {
            let sp = self.get(self.sp);
            let sp = self.add(sp, -16);
            self.set(self.sp, sp);
        }
        self.jump(fail);
        self.at(after);
        Some(back)
    }

    /// A bracket. Returns the block that goes back into it and the index
    /// after its ket.
    fn group(&mut self, bra: usize, zero: Zero, fail: Block) -> Option<(Block, usize)> {
        let ket = *self.kets.get(bra)?;
        let Inst::Ket {
            kind, cap, pops, ..
        } = *self.insts().get(ket)?
        else {
            return None;
        };
        let runs = match self.insts().get(bra)? {
            Inst::Once { .. } => Runs::Once,
            Inst::Group { .. } => Runs::Frames,
            Inst::Cond { .. } => Runs::Cond { frames: pops },
            _ => Runs::InPlace,
        };
        let branches = self.branches(bra, ket)?;
        // A conditional group notes its branch.
        let choice = matches!(runs, Runs::Cond { .. }) || self.has_choice(bra + 1, ket);
        // A possessive group with no iteration takes no frame.
        if zero != Zero::No && kind != OP_KETRPOS {
            self.count();
        }
        let back = match (kind, zero) {
            (OP_KET, Zero::No) => self.plain(&branches, runs, cap, choice, fail)?,
            (OP_KET, Zero::Last) => self.optional(&branches, runs, cap, fail)?,
            (OP_KET, Zero::First) => self.optional_last(&branches, runs, cap, fail)?,
            (OP_KETRMAX, Zero::No | Zero::Last) => {
                let captures = self.has_capture(bra + 1, ket + 1);
                let zero = zero == Zero::Last;
                self.repeated(&branches, runs, cap, pops, choice, captures, zero, fail)?
            }
            (OP_KETRMIN, Zero::No | Zero::First) => {
                let zero = zero == Zero::First;
                self.repeated_lazily(&branches, runs, cap, pops, choice, zero, fail)?
            }
            (OP_KETRPOS, Zero::No | Zero::Last) => {
                let caps = self.captures(bra + 1, ket + 1);
                self.possessive(&branches, cap, &caps, zero == Zero::Last, fail)?
            }
            _ => return None,
        };
        Some((back, ket + 1))
    }

    /// The branches of a bracket that starts at `gstart`.
    fn body(
        &mut self,
        branches: &[(usize, usize)],
        runs: Runs,
        gstart: Variable,
        fail: Block,
    ) -> Option<Block> {
        if runs == Runs::Once {
            let (at, end) = (branches.first()?.0 - 1, branches.last()?.1);
            return self.once(at, end, Once::Group, gstart, fail);
        }
        if let Runs::Cond { frames } = runs {
            return self.cond(branches, frames, fail);
        }
        let counts_all = runs == Runs::Frames;
        if let [(from, to)] = *branches {
            if counts_all {
                self.count();
            }
            return self.seq(from, to, fail);
        }
        let sure = std::mem::replace(&mut self.sure, false);
        let (joined, which) = (self.block(), self.var());
        let last = branches.len() - 1;
        let mut fails = Vec::new();
        let (live, low) = (self.live, self.low);
        let (mut most, mut least) = (live, usize::MAX);
        for (k, &(from, to)) in branches.iter().enumerate() {
            let next = if k == last { fail } else { self.block() };
            (self.live, self.low) = (live, low);
            if k > 0 {
                // A negative assertion looked at this text.
                if self.apart {
                    self.note_last(false);
                }
                let s = self.get(gstart);
                self.set(self.eptr, s);
            }
            if counts_all || k != last {
                self.count();
            }
            fails.push(self.seq(from, to, next)?);
            self.mark(which, k as i64);
            (most, least) = (most.max(self.live), least.min(self.low));
            self.jump(joined);
            if k != last {
                self.at(next);
            }
        }
        (self.live, self.low) = (most, least);
        let back = self.block();
        self.at(back);
        let n = if self.nested {
            self.pop::<1>()[0]
        } else {
            self.get(which)
        };
        for (k, &into) in fails.iter().enumerate() {
            if k == last {
                self.jump(into);
            } else {
                let more = self.block();
                let is = self.em.b.ins().icmp_imm_u(IntCC::Equal, n, k as i64);
                self.br(is, into, more);
                self.at(more);
            }
        }
        self.at(joined);
        self.sure = sure;
        Some(back)
    }

    /// The branches of a conditional group, the first one with its condition
    /// before it. Without a second one a false condition goes on after the
    /// group.
    ///
    /// Adapted from FerricPHP, by Remo Laubacher.
    fn cond(&mut self, branches: &[(usize, usize)], frames: bool, fail: Block) -> Option<Block> {
        let ((at, to), second) = match *branches {
            [first] => (first, (first.1, first.1)),
            [first, second] => (first, second),
            _ => return None,
        };
        let (yes, no) = (self.block(), self.block());
        let mut start = None;
        let from = match *self.insts().get(at)? {
            Inst::IsSet(caps) => {
                let (s, _) = self.captured(caps);
                let none = self.em.int(-1);
                let set = self.cmp(IntCC::NotEqual, s, none);
                self.br(set, yes, no);
                at + 1
            }
            Inst::Look { negative, end, .. } => {
                let end = end as usize;
                let (keep, e) = (self.var(), self.get(self.eptr));
                self.set(keep, e);
                start = Some(keep);
                let (hit, miss) = if negative { (no, yes) } else { (yes, no) };
                self.holds(at, end, keep, hit, miss)?;
                end + 1
            }
            _ => return None,
        };
        let sure = std::mem::replace(&mut self.sure, false);
        let (joined, which) = (self.block(), self.var());
        let (live, low) = (self.live, self.low);
        let (mut most, mut least) = (live, usize::MAX);
        let mut fails = [fail; 2];
        for (k, (block, (from, to))) in [(yes, (from, to)), (no, second)].into_iter().enumerate() {
            self.at(block);
            (self.live, self.low) = (live, low);
            if let Some(start) = start {
                let e = self.get(start);
                self.set(self.eptr, e);
            }
            if frames {
                self.count();
            }
            fails[k] = self.seq(from, to, fail)?;
            self.mark(which, k as i64);
            (most, least) = (most.max(self.live), least.min(self.low));
            self.jump(joined);
        }
        self.sure = sure;
        (self.live, self.low) = (most, least);
        if !self.nested && fails == [fail; 2] {
            self.at(joined);
            return Some(fail);
        }
        let back = self.block();
        self.at(back);
        let n = if self.nested {
            self.pop::<1>()[0]
        } else {
            self.get(which)
        };
        self.br(n, fails[1], fails[0]);
        self.at(joined);
        Some(back)
    }

    /// Goes to `hit` when the text at `start` matches the assertion at `at`,
    /// a condition without captures, and to `miss` when it does not.
    fn holds(
        &mut self,
        at: usize,
        end: usize,
        start: Variable,
        hit: Block,
        miss: Block,
    ) -> Option<()> {
        let (live, low, sp) = (self.live, self.low, self.get(self.sp));
        // Nothing goes back into it, so its state needs no stack.
        let nested = std::mem::replace(&mut self.nested, false);
        let branches = self.branches(at, end)?;
        let bad = self.block();
        // A match can go on after a false condition too.
        let apart = std::mem::replace(&mut self.apart, true);
        let back = self.body(&branches, Runs::Frames, start, bad)?;
        (self.nested, self.apart) = (nested, apart);
        if back != bad {
            self.set(self.sp, sp);
        }
        self.note_last(false);
        self.jump(hit);
        self.at(bad);
        let one_more = self.reads_one_more(at, end)?;
        self.note_last(one_more);
        self.jump(miss);
        (self.live, self.low) = (live, low);
        Some(())
    }

    /// Sets a capture at the end of its bracket.
    fn capture(&mut self, cap: u16, gstart: Variable, fail: Block) -> Block {
        if cap == 0 {
            return fail;
        }
        let (at, buf) = (16 * (i32::from(cap) - 1), self.buf);
        let keep = !self.sure && self.has_old(cap);
        if keep {
            let old = [self.load(buf, at), self.load(buf, at + 8)];
            self.push(&old);
        }
        let (s, e) = (self.get(gstart), self.get(self.eptr));
        self.store(s, buf, at);
        self.store(e, buf, at + 8);
        if self.sure {
            // Every match sets it again.
            return fail;
        }
        let back = self.block();
        self.aside(back, |tries| {
            let [s, e] = if keep {
                tries.pop::<2>()
            } else {
                let none = tries.em.int(-1);
                [none, none]
            };
            tries.store(s, buf, at);
            tries.store(e, buf, at + 8);
            tries.jump(fail);
        });
        back
    }

    /// A bracket that matches once.
    fn plain(
        &mut self,
        branches: &[(usize, usize)],
        runs: Runs,
        cap: u16,
        choice: bool,
        fail: Block,
    ) -> Option<Block> {
        let gstart = self.var();
        let needs = cap != 0 || branches.len() > 1;
        // Nothing goes back into an atomic group.
        let fail = if self.nested && needs && choice && runs != Runs::Once {
            let old = self.get(gstart);
            self.push(&[old]);
            let undo = self.block();
            self.aside(undo, |tries| {
                let [old] = tries.pop::<1>();
                tries.set(gstart, old);
                tries.jump(fail);
            });
            undo
        } else {
            fail
        };
        if needs {
            let e = self.get(self.eptr);
            self.set(gstart, e);
        }
        let back = self.body(branches, runs, gstart, fail)?;
        Some(self.capture(cap, gstart, back))
    }

    /// A bracket that matches once or not at all, the first rather.
    fn optional(
        &mut self,
        branches: &[(usize, usize)],
        runs: Runs,
        cap: u16,
        fail: Block,
    ) -> Option<Block> {
        let (gstart, mark, nested) = (self.var(), self.var(), self.nested);
        if nested {
            let old = self.get(gstart);
            self.push(&[old]);
        }
        let e = self.get(self.eptr);
        self.set(gstart, e);
        let (none, after, back) = (self.block(), self.block(), self.block());
        let low = self.low;
        let sure = std::mem::replace(&mut self.sure, false);
        let into = self.body(branches, runs, gstart, none)?;
        let into = self.capture(cap, gstart, into);
        self.sure = sure;
        self.mark(mark, 1);
        self.jump(after);
        self.at(none);
        // A negative assertion looked at this text.
        if self.apart {
            self.note_last(false);
        }
        let e = self.get(gstart);
        self.set(self.eptr, e);
        self.low = low;
        self.mark(mark, 0);
        self.jump(after);
        self.at(back);
        if nested {
            let [m] = self.pop::<1>();
            let out = self.block();
            self.br(m, into, out);
            self.at(out);
            let [old] = self.pop::<1>();
            self.set(gstart, old);
            self.jump(fail);
        } else {
            let m = self.get(mark);
            self.br(m, into, fail);
        }
        self.at(after);
        Some(back)
    }

    /// A bracket that matches not at all or once, the first rather. Its
    /// frame for no match is counted.
    fn optional_last(
        &mut self,
        branches: &[(usize, usize)],
        runs: Runs,
        cap: u16,
        fail: Block,
    ) -> Option<Block> {
        let (gstart, mark, nested) = (self.var(), self.var(), self.nested);
        if nested {
            let old = self.get(gstart);
            self.push(&[old]);
        }
        let e = self.get(self.eptr);
        self.set(gstart, e);
        let (none, after, back) = (self.block(), self.block(), self.block());
        let (live, low) = (self.live, self.low);
        self.mark(mark, 0);
        self.jump(after);

        self.at(back);
        let m = if nested {
            self.pop::<1>()[0]
        } else {
            self.get(mark)
        };
        let (again, once) = (self.block(), self.block());
        self.br(m, again, once);
        self.at(once);
        // A negative assertion looked at this text.
        if self.apart {
            self.note_last(false);
        }
        let e = self.get(gstart);
        self.set(self.eptr, e);
        // The frame for no match is gone.
        (self.live, self.low) = (live - 1, low);
        let sure = std::mem::replace(&mut self.sure, false);
        let into = self.body(branches, runs, gstart, none)?;
        let into = self.capture(cap, gstart, into);
        self.sure = sure;
        self.mark(mark, 1);
        self.jump(after);
        self.at(again);
        self.jump(into);
        self.at(none);
        if nested {
            let [old] = self.pop::<1>();
            self.set(gstart, old);
        }
        self.jump(fail);
        self.at(after);
        self.live = self.live.max(live);
        self.low = low + usize::from(nested);
        Some(back)
    }

    /// A bracket with a lazy repeat without an upper limit. With `zero`, the
    /// frame for no iteration is counted.
    ///
    /// The rest of the pattern starts with a word on the stack, the position
    /// and two bits. The word stays there during the next iteration, and
    /// tells what to go back to when that one fails.
    #[allow(clippy::too_many_arguments)]
    fn repeated_lazily(
        &mut self,
        branches: &[(usize, usize)],
        runs: Runs,
        cap: u16,
        pops: bool,
        choice: bool,
        zero: bool,
        fail: Block,
    ) -> Option<Block> {
        /// No iteration is before the word.
        const FIRST: i64 = 1;
        /// The iteration before the word was empty, so no other follows.
        const EMPTY: i64 = 2;
        let needs = cap != 0 || branches.len() > 1 || pops;
        let save = needs && choice;
        let gstart = self.var();
        let (iter, iter_fail) = (self.block(), self.block());
        let (back, after) = (self.block(), self.block());
        let begins = self.live;
        let live = begins - usize::from(zero);
        let word = self.place(FIRST);
        self.push(&[word]);
        let low = self.low;
        self.jump(if zero { after } else { iter });

        self.at(iter);
        self.live = live;
        let sp = self.get(self.sp);
        let top = self.add(sp, self.reserve);
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, top, self.stack_end);
        self.need(ok, self.room);
        self.room_used = true;
        let outer = std::mem::replace(&mut self.nested, true);
        let again = std::mem::replace(&mut self.again, true);
        let sure = std::mem::replace(&mut self.sure, false);
        if save {
            let old = self.get(gstart);
            self.push(&[old]);
        }
        if needs {
            let e = self.get(self.eptr);
            self.set(gstart, e);
        }
        let into = self.body(branches, runs, gstart, iter_fail)?;
        let into = self.capture(cap, gstart, into);
        let inside = self.live;
        if pops {
            let (s, e) = (self.get(gstart), self.get(self.eptr));
            let (empty, more) = (self.block(), self.block());
            let is = self.cmp(IntCC::Equal, e, s);
            self.br(is, empty, more);
            self.at(empty);
            let word = self.place(EMPTY);
            self.push(&[word]);
            self.low -= 1;
            self.jump(after);
            self.at(more);
        }
        self.count();
        let word = self.place(0);
        self.push(&[word]);
        let (frames, words) = (self.live - live, self.low - low);
        if frames * self.iteration.1 > self.iteration.0 * words {
            self.iteration = (frames, words);
        }
        self.jump(after);
        self.nested = outer;
        self.again = again;
        self.sure = sure;

        self.at(iter_fail);
        if save {
            let [old] = self.pop::<1>();
            self.set(gstart, old);
        }
        let [word] = self.pop::<1>();
        let first = self.em.b.ins().band_imm_u(word, FIRST);
        self.br(first, fail, into);

        self.at(back);
        // A negative assertion looked at this text.
        if self.apart {
            self.note_last(false);
        }
        let sp = self.get(self.sp);
        let word = self.load(sp, -8);
        if pops {
            let (empty, more) = (self.block(), self.block());
            let is = self.em.b.ins().band_imm_u(word, EMPTY);
            self.br(is, empty, more);
            self.at(empty);
            self.pop::<1>();
            self.jump(into);
            self.at(more);
        }
        let e = self.em.b.ins().ushr_imm_u(word, 2);
        self.set(self.eptr, e);
        self.jump(iter);

        self.at(after);
        self.low = low;
        // Only an empty iteration leaves frames that no finished one has.
        self.live = if pops { begins.max(inside) } else { begins };
        Some(back)
    }

    /// The position with two bits below it.
    fn place(&mut self, bits: i64) -> Value {
        let e = self.get(self.eptr);
        let e = self.em.b.ins().ishl_imm_u(e, 2);
        self.add(e, bits)
    }

    /// A bracket with a greedy repeat without an upper limit.
    #[allow(clippy::too_many_arguments)]
    fn repeated(
        &mut self,
        branches: &[(usize, usize)],
        runs: Runs,
        cap: u16,
        pops: bool,
        choice: bool,
        captures: bool,
        zero: bool,
        fail: Block,
    ) -> Option<Block> {
        let needs = cap != 0 || branches.len() > 1 || pops;
        let save = needs && choice;
        // An iteration that leaves nothing behind goes back by its word
        // alone, and no iteration at all is one word more.
        let simple = !choice && !captures;
        let marks = zero && !simple;
        let gstart = self.var();
        let outside = self.low;
        let (iter, iter_fail, after) = (self.block(), self.block(), self.block());
        if save {
            let old = self.get(gstart);
            self.push(&[old]);
        }
        let e = self.get(self.eptr);
        if marks {
            let twice = self.em.b.ins().ishl_imm_u(e, 1);
            let word = self.add(twice, 1);
            self.push(&[word]);
        } else {
            let none = self.em.int(0);
            if zero {
                let word = self.add(e, 1);
                self.push(&[none, word]);
            } else {
                self.push(&[none]);
            }
        }
        self.jump(iter);

        self.at(iter);
        let sp = self.get(self.sp);
        let top = self.add(sp, self.reserve);
        let ok = self.cmp(IntCC::UnsignedLessThanOrEqual, top, self.stack_end);
        self.need(ok, self.room);
        self.room_used = true;
        let (live, low) = (self.live, self.low);
        let outer = std::mem::replace(&mut self.nested, true);
        let again = std::mem::replace(&mut self.again, true);
        let sure = std::mem::replace(&mut self.sure, false);
        if needs {
            let e = self.get(self.eptr);
            self.set(gstart, e);
        }
        let into = self.body(branches, runs, gstart, iter_fail)?;
        let into = self.capture(cap, gstart, into);
        let words = self.low - low + 1 + usize::from(save);
        let e = self.get(self.eptr);
        if pops {
            // An empty iteration leaves the group without a point.
            let s = self.get(gstart);
            let (empty, more) = (self.block(), self.block());
            let is = self.cmp(IntCC::Equal, e, s);
            self.br(is, empty, more);
            self.at(empty);
            if marks {
                let none = self.em.int(0);
                self.push(&[none]);
            }
            self.jump(after);
            self.at(more);
        }
        self.count();
        let frames = self.live - live;
        if frames * self.iteration.1 > self.iteration.0 * words {
            self.iteration = (frames, words);
        }
        if save {
            let s = self.get(gstart);
            self.push(&[s]);
        }
        let word = if marks {
            self.em.b.ins().ishl_imm_u(e, 1)
        } else {
            self.add(e, 1)
        };
        self.push(&[word]);
        self.jump(iter);
        self.nested = outer;
        self.again = again;
        self.sure = sure;

        self.at(iter_fail);
        // A negative assertion looked at this text.
        if self.apart {
            self.note_last(false);
        }
        let [word] = self.pop::<1>();
        if save {
            let [s] = self.pop::<1>();
            self.set(gstart, s);
        }
        if marks {
            let e = self.em.b.ins().ushr_imm_u(word, 1);
            self.set(self.eptr, e);
            let first = self.em.b.ins().band_imm_u(word, 1);
            self.push(&[first]);
            self.jump(after);
        } else {
            let leave = self.block();
            self.br(word, leave, fail);
            self.at(leave);
            let e = self.add(word, -1);
            self.set(self.eptr, e);
            self.jump(after);
        }
        let back = if marks {
            let back = self.block();
            self.at(back);
            let [first] = self.pop::<1>();
            self.br(first, fail, into);
            back
        } else {
            into
        };
        self.at(after);
        // The words before the first iteration make up for those that the
        // end of the last one takes back. Only an empty iteration leaves
        // frames that no finished one has.
        self.low = outside;
        if !pops {
            self.live = live;
        }
        Some(back)
    }

    /// A bracket with a possessive repeat without an upper limit. Nothing
    /// goes back into an iteration after its end, and its frames are gone.
    fn possessive(
        &mut self,
        branches: &[(usize, usize)],
        cap: u16,
        caps: &[u16],
        zero: bool,
        fail: Block,
    ) -> Option<Block> {
        let (gstart, any) = (self.var(), self.var());
        let (_, undo) = self.keep_captures(caps, fail);
        let (live, low) = (self.live, self.low);
        let sp = self.get(self.sp);
        if !zero {
            let none = self.em.int(0);
            self.set(any, none);
        }
        let (iter, iter_fail, after) = (self.block(), self.block(), self.block());
        self.jump(iter);

        self.at(iter);
        let nested = std::mem::replace(&mut self.nested, false);
        let again = std::mem::replace(&mut self.again, true);
        let sure = std::mem::replace(&mut self.sure, false);
        let s = self.get(self.eptr);
        self.set(gstart, s);
        let into = self.body(branches, Runs::Frames, gstart, iter_fail)?;
        self.capture(cap, gstart, into);
        self.nested = nested;
        self.again = again;
        self.sure = sure;
        self.set(self.sp, sp);
        if !zero {
            let one = self.em.int(1);
            self.set(any, one);
        }
        // An empty iteration is the last one.
        let (s, e) = (self.get(gstart), self.get(self.eptr));
        let is = self.cmp(IntCC::Equal, e, s);
        self.br(is, after, iter);

        self.at(iter_fail);
        // A negative assertion looked at this text.
        if self.apart {
            self.note_last(false);
        }
        let s = self.get(gstart);
        self.set(self.eptr, s);
        if zero {
            self.jump(after);
        } else {
            let any = self.get(any);
            self.br(any, after, undo);
        }
        self.at(after);
        (self.live, self.low) = (live, low);
        Some(undo)
    }

    /// The repeats that branches begin with, when a failed try rules out
    /// the starts inside their runs, and whether that needs `long_bails`.
    fn find_leads(&self) -> Option<(Vec<usize>, bool)> {
        let ket = *self.kets.first()?;
        let branches = self.branches(0, ket)?;
        let insts = self.insts();
        // A later start in the run gives the capture another text. The
        // interpreter passes no starts with a call either.
        let refers = |inst: &Inst| {
            matches!(
                inst,
                Inst::Ref { .. } | Inst::RefRep { .. } | Inst::IsSet(_) | Inst::Call { .. }
            )
        };
        if insts.iter().any(refers) {
            return None;
        }
        // The first code units of each branch, and those among them that the
        // code decides on by itself.
        let (mut leads, mut sets) = (Vec::new(), Vec::<(Set, Set)>::new());
        for &(from, _) in &branches {
            let mut i = from;
            while let Some(&(Inst::Bra { next: NONE } | Inst::Group { next: NONE })) = insts.get(i)
            {
                match *insts.get(*self.kets.get(i)?)? {
                    Inst::Ket { kind: OP_KET, .. } => i += 1,
                    _ => break,
                }
            }
            // A try that reaches the repeat has passed the test of its place,
            // so a match from a later start in the run gives one from this
            // start too.
            while let Some(Inst::WordBoundary(_)) = insts.get(i) {
                i += 1;
            }
            if let Inst::Rep {
                min: 0..=1,
                max: UNLIMITED,
                ..
            } = *insts.get(i)?
            {
                leads.push(i);
            }
            if branches.len() == 1 {
                continue;
            }
            let (mut all, mut own) = ([false; 256], [false; 256]);
            loop {
                let (item, repeated, min) = match *insts.get(i)? {
                    Inst::One(item) => (item, false, 1),
                    Inst::Rep { item, min, .. } => (item, true, min),
                    _ => return None,
                };
                let any = self.lead_set(item, repeated)?;
                let mut sure = any;
                if self.wide(item) == Wide::Ask {
                    sure[LONG..].fill(false);
                }
                for c in 0..256 {
                    all[c] |= any[c];
                    own[c] |= sure[c];
                }
                if min > 0 {
                    break;
                }
                i += 1;
            }
            sets.push((all, own));
        }
        let mut shared = false;
        for (k, (a, own_a)) in sets.iter().enumerate() {
            for (b, own_b) in &sets[k + 1..] {
                // The search goes to the interpreter at a character that
                // both branches ask about, so no start after it is passed.
                if (0..256).any(|c| a[c] && b[c] && (own_a[c] || own_b[c])) {
                    return None;
                }
                shared |= (0..256).any(|c| a[c] && b[c]);
            }
        }
        let long_bails = shared && !leads.is_empty();
        Some((leads, long_bails))
    }
}
