//! The call into the native code of a pattern.
//!
//! A call passes the native code one `Ctx`, which has what the code reads
//! and the places it writes back. The code calls back into Rust only for
//! `has_long()` and `same_char()`.

use std::mem::offset_of;
use std::sync::Arc;

use pcre2_oxide::raw::internal::{
    same_without_case, Ask, Attempt, Call, Native, StackNeeds, CALL_FIELDS, NATIVE_BAIL,
    NATIVE_MATCH, NATIVE_ROOM,
};
use pcre2_oxide::raw::{
    PCRE2_ALT_CIRCUMFLEX, PCRE2_DOLLAR_ENDONLY, PCRE2_ENDANCHORED, PCRE2_ERROR_INTERNAL,
    PCRE2_NOTBOL, PCRE2_NOTEMPTY, PCRE2_NOTEMPTY_ATSTART, PCRE2_NOTEOL,
};

use pcre2_oxide::raw::match_data::Word;

use crate::exec::ExecMemory;

/// The code turns back, and the match runs in the
/// interpreter.
pub(crate) const BAIL: i32 = NATIVE_BAIL;
/// The code needs a longer stack.
pub(crate) const ROOM: i32 = NATIVE_ROOM;

/// `^` fails, `PCRE2_NOTBOL`.
pub(crate) const F_NOTBOL: u64 = 1;
/// `$` fails, `PCRE2_NOTEOL`.
pub(crate) const F_NOTEOL: u64 = 2;
/// `$` matches only at the very end, `PCRE2_DOLLAR_ENDONLY`.
pub(crate) const F_DOLLAR_ENDONLY: u64 = 4;
/// A match of the empty string at the start of this try fails,
/// `PCRE2_NOTEMPTY` and `PCRE2_NOTEMPTY_ATSTART`.
pub(crate) const F_EMPTY_FAILS: u64 = 8;
/// A match ends at the end of the subject, `PCRE2_ENDANCHORED`.
pub(crate) const F_END_ANCHORED: u64 = 16;
/// `^` in multiline mode matches after a newline that ends the subject,
/// `PCRE2_ALT_CIRCUMFLEX`.
pub(crate) const F_ALT_CIRCUMFLEX: u64 = 32;

/// What a call passes to the native code. Every field is a word, so the
/// offsets are the same on every target. The fields are those of a `Call`,
/// in its order.
#[repr(C)]
pub(crate) struct Ctx {
    /// The subject up to its end, which a scan of a substring may put
    /// before the true end.
    pub subject: *const u8,
    pub len: usize,
    pub true_end: usize,
    /// The start of the first try, and on return the last start that is done
    /// with.
    pub start: usize,
    /// The last start that the code may try.
    pub last_start: usize,
    pub start_offset: usize,
    /// The character tables of the pattern.
    pub tables: *const u8,
    /// The bitmaps of the classes, 32 bytes each, and after them the one of
    /// the first code units.
    pub classes: *const u8,
    /// The buffer of the frames, the captures first.
    pub buf: *mut u64,
    pub match_limit: u64,
    /// The `F_` bits.
    pub flags: u64,
    /// The end of a match.
    pub end: usize,
    /// The earliest and the furthest positions that the try looked at.
    pub start_used: usize,
    pub last_used: usize,
    /// The stack of the code and its end.
    pub stack: usize,
    pub stack_end: usize,
    /// The place after a code unit that a match must have, up to which a
    /// try needs no search for one.
    pub req: usize,
}

// The native code reads a `Call` as a `Ctx`.
const _: () = {
    let ctx = [
        offset_of!(Ctx, subject),
        offset_of!(Ctx, len),
        offset_of!(Ctx, true_end),
        offset_of!(Ctx, start),
        offset_of!(Ctx, last_start),
        offset_of!(Ctx, start_offset),
        offset_of!(Ctx, tables),
        offset_of!(Ctx, classes),
        offset_of!(Ctx, buf),
        offset_of!(Ctx, match_limit),
        offset_of!(Ctx, flags),
        offset_of!(Ctx, end),
        offset_of!(Ctx, start_used),
        offset_of!(Ctx, last_used),
        offset_of!(Ctx, stack),
        offset_of!(Ctx, stack_end),
        offset_of!(Ctx, req),
    ];
    let mut k = 0;
    while k < ctx.len() {
        assert!(ctx[k] == CALL_FIELDS[k] && ctx[k] == 8 * k);
        k += 1;
    }
    assert!(size_of::<Ctx>() == 8 * ctx.len());
};

/// The offsets of the fields of `Ctx` for the code generator.
pub(crate) mod off {
    use super::*;

    const fn at(offset: usize) -> i32 {
        offset as i32
    }

    pub const SUBJECT: i32 = at(offset_of!(Ctx, subject));
    pub const LEN: i32 = at(offset_of!(Ctx, len));
    pub const TRUE_END: i32 = at(offset_of!(Ctx, true_end));
    pub const START: i32 = at(offset_of!(Ctx, start));
    pub const LAST_START: i32 = at(offset_of!(Ctx, last_start));
    pub const START_OFFSET: i32 = at(offset_of!(Ctx, start_offset));
    pub const TABLES: i32 = at(offset_of!(Ctx, tables));
    pub const CLASSES: i32 = at(offset_of!(Ctx, classes));
    pub const BUF: i32 = at(offset_of!(Ctx, buf));
    pub const MATCH_LIMIT: i32 = at(offset_of!(Ctx, match_limit));
    pub const FLAGS: i32 = at(offset_of!(Ctx, flags));
    pub const LAST_USED: i32 = at(offset_of!(Ctx, last_used));
    pub const START_USED: i32 = at(offset_of!(Ctx, start_used));
    pub const END: i32 = at(offset_of!(Ctx, end));
    pub const STACK: i32 = at(offset_of!(Ctx, stack));
    pub const STACK_END: i32 = at(offset_of!(Ctx, stack_end));
    pub const REQ: i32 = at(offset_of!(Ctx, req));
}

/// `has_long()` when the test does not have the character.
pub(crate) const LONG_NO: i64 = 0;
/// `has_long()` when there is no valid character of three or four bytes.
pub(crate) const LONG_BROKEN: i64 = 1;

/// The length of the character at `p` when `ask` has it, for a character
/// of three or four bytes, or `LONG_NO` or `LONG_BROKEN`.
///
/// # Safety
///
/// `ask` points to a live test, and `left` bytes from `p` on are readable.
#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn has_long(ask: *const Ask, p: *const u8, left: usize) -> i64 {
    // SAFETY: the caller gives such pointers.
    let (ask, bytes) = unsafe { (&*ask, std::slice::from_raw_parts(p, left.min(4))) };
    let Some(c) = first_char(bytes).filter(|c| c.len_utf8() > 2) else {
        return LONG_BROKEN;
    };
    match ask.has(u32::from(c)) {
        Some(true) => c.len_utf8() as i64,
        Some(false) => LONG_NO,
        None => LONG_BROKEN,
    }
}

/// The first character of a text, or `None` when it is broken.
fn first_char(bytes: &[u8]) -> Option<char> {
    let len = match bytes.first()? {
        0..=0x7f => 1,
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    };
    std::str::from_utf8(bytes.get(..len)?).ok()?.chars().next()
}

/// The length of the character at `p`, and in the next byte that of the one
/// at `q`, when they are the same without case. Otherwise `LONG_NO`, or
/// `LONG_BROKEN` when one of them is broken. `p` is in the reference.
///
/// # Safety
///
/// The bytes from `p` and from `q` up to `end` are readable parts of one
/// subject.
#[allow(unsafe_code)]
pub(crate) unsafe extern "C" fn same_char(p: *const u8, q: *const u8, end: *const u8) -> i64 {
    let first = |at: *const u8| {
        let left = end.addr().saturating_sub(at.addr());
        // SAFETY: the caller gives such pointers.
        first_char(unsafe { std::slice::from_raw_parts(at, left.min(4)) })
    };
    let (Some(d), Some(c)) = (first(p), first(q)) else {
        return LONG_BROKEN;
    };
    if same_without_case(c.into(), d.into(), 0) {
        (d.len_utf8() | c.len_utf8() << 8) as i64
    } else {
        LONG_NO
    }
}

/// What the code needs of its caller.
pub(crate) struct Needs {
    /// The frames that the code leaves below the limit of a match.
    pub spare: u32,
    /// The words that the stack has to have free at the start of a try.
    pub reserve: usize,
    /// The most frames that the interpreter has at once, those of finished
    /// iterations aside.
    pub depth: usize,
    /// The most frames of a finished iteration and the least words that it
    /// leaves on the stack, for the group with the most frames to a word.
    pub iteration: (usize, usize),
    /// Whether the code pushes nothing.
    pub stackless: bool,
}

/// The native code of a pattern and the data that it reads.
pub(crate) struct JitCode {
    mem: ExecMemory,
    classes: Box<[[u8; 32]]>,
    /// The code has the addresses of these tests in it.
    _asks: Box<[Arc<Ask>]>,
    needs: Needs,
}

impl JitCode {
    /// # Safety
    ///
    /// `mem` has the code of a function `extern "C" fn(*mut Ctx) -> i32`
    /// that the emitter made from a program with `classes` and `asks`, whose
    /// addresses are the only ones that it passes to `has_long()`. It passes
    /// parts of the subject to `same_char()`. It reads and writes only
    /// through the pointers of its `Ctx`, inside the lengths that the `Ctx`
    /// gives. The code writes its stack only between `stack` and `stack_end`.
    pub(crate) unsafe fn new(
        mem: ExecMemory,
        classes: Box<[[u8; 32]]>,
        asks: Box<[Arc<Ask>]>,
        needs: Needs,
    ) -> JitCode {
        JitCode {
            mem,
            classes,
            _asks: asks,
            needs,
        }
    }

    /// `Native::attempt()` after its checks. Any limit turns back, so that
    /// the interpreter gives the error of the limit.
    fn run_tries(&self, at: &mut Attempt<'_>) -> i32 {
        let needs = &self.needs;
        let limit = at.match_limit.min(at.depth_limit);
        let limit = u64::from(limit.saturating_sub(needs.spare));
        // The interpreter makes the buffer larger at a depth of frames, and
        // the heap limit of a later match meets the buffer that is left. So
        // a match that could go that deep is for the interpreter. The words
        // on the stack tell how many iterations are finished.
        let grow = at.frames.grow_depth();
        if limit == 0 || grow <= needs.depth {
            return BAIL;
        }
        let need = at.base + needs.reserve;
        let most = match needs.iteration {
            (0, _) => usize::MAX,
            (frames, words) => need + (grow - 1 - needs.depth) * words / frames,
        };
        if at.frames.words().len() < need && at.frames.room(need).is_err() {
            return BAIL;
        }
        let flags = flags(at);
        let mut start = at.start;
        loop {
            let words = at.frames.words();
            let (buf, cap) = (words.as_mut_ptr().cast::<u64>(), words.len());
            let mut ctx = Ctx {
                subject: at.subject.as_ptr(),
                len: at.subject.len(),
                true_end: at.true_end,
                start,
                last_start: at.last_start,
                start_offset: at.start_offset,
                tables: at.tables.as_ptr(),
                classes: self.classes.as_ptr().cast(),
                buf,
                match_limit: limit - 1,
                flags,
                last_used: 0,
                start_used: 0,
                end: start,
                stack: buf as usize + 8 * at.base,
                stack_end: buf as usize + 8 * cap.min(most),
                req: usize::MAX,
            };
            // SAFETY: the memory has the code of such a function, as `new`
            // requires.
            let entry: unsafe extern "C" fn(*mut Ctx) -> i32 =
                unsafe { std::mem::transmute(self.mem.addr()) };
            // SAFETY: the code reads and writes only through the `Ctx`, whose
            // pointers and lengths are those of live slices.
            let rc = unsafe { entry(&mut ctx) };
            if rc == ROOM {
                start = ctx.start;
                // A try that ran out of stack may have set captures.
                at.frames.words()[..at.base].fill(Word::UNSET);
                if cap >= most || at.frames.room(most.min(cap * 2)).is_err() {
                    return BAIL;
                }
                continue;
            }
            at.start = ctx.start;
            at.end = ctx.end;
            at.last_used = ctx.last_used;
            at.start_used = ctx.start_used;
            if rc == NATIVE_MATCH {
                let caps = &at.frames.words()[..at.base];
                at.otop = (0..at.base / 2)
                    .rev()
                    .find(|&c| caps[2 * c + 1] != Word::UNSET)
                    .map_or(0, |c| 2 * c + 2);
            }
            return rc;
        }
    }
}

/// The `F_` bits of a match.
fn flags(at: &Attempt<'_>) -> u64 {
    bits(at.moptions, at.poptions, at.start == at.start_offset)
}

/// The `F_` bits of the options of a match and of its pattern, for a try
/// at the start offset or after it.
fn bits(moptions: u32, poptions: u32, at_offset: bool) -> u64 {
    let empty_fails =
        moptions & PCRE2_NOTEMPTY != 0 || (moptions & PCRE2_NOTEMPTY_ATSTART != 0 && at_offset);
    let bits = [
        (moptions & PCRE2_NOTBOL != 0, F_NOTBOL),
        (moptions & PCRE2_NOTEOL != 0, F_NOTEOL),
        (poptions & PCRE2_DOLLAR_ENDONLY != 0, F_DOLLAR_ENDONLY),
        (empty_fails, F_EMPTY_FAILS),
        (
            (moptions | poptions) & PCRE2_ENDANCHORED != 0,
            F_END_ANCHORED,
        ),
        (poptions & PCRE2_ALT_CIRCUMFLEX != 0, F_ALT_CIRCUMFLEX),
    ];
    bits.iter().filter(|(on, _)| *on).fold(0, |f, (_, b)| f | b)
}

impl Native for JitCode {
    fn stackless(&self) -> Option<usize> {
        self.needs.stackless.then_some(self.needs.depth)
    }

    fn stack_needs(&self) -> Option<StackNeeds> {
        let needs = &self.needs;
        (!needs.stackless).then_some(StackNeeds {
            reserve: needs.reserve,
            depth: needs.depth,
            iteration: needs.iteration,
        })
    }

    fn quick(&self, call: &mut Call<'_>) -> i32 {
        let rc = self.run_quick(call);
        // After `ROOM` the call comes again with a larger stack.
        #[cfg(any(test, feature = "__fuzzing"))]
        if rc != ROOM {
            crate::tally::note(rc != BAIL);
        }
        #[cfg(test)]
        probe::BAILS.with(|n| n.set(n.get() + usize::from(rc == BAIL)));
        rc
    }

    fn attempt(&self, at: &mut Attempt<'_>) -> i32 {
        let rc = self.run_attempt(at);
        #[cfg(any(test, feature = "__fuzzing"))]
        crate::tally::note(rc != BAIL);
        #[cfg(test)]
        probe::BAILS.with(|n| n.set(n.get() + usize::from(rc == BAIL)));
        rc
    }
}

impl JitCode {
    /// `Native::quick()`.
    #[inline(always)]
    fn run_quick(&self, call: &mut Call<'_>) -> i32 {
        let needs = &self.needs;
        // Code that pushes has the words of a try on its stack.
        if !needs.stackless && call.stack_words() < needs.reserve {
            return PCRE2_ERROR_INTERNAL;
        }
        #[cfg(test)]
        probe::ENTRIES.with(|n| n.set(n.get() + 1));
        // The code tries starts up to the last one without checks of its
        // own in release builds, and reads the code unit at each start but
        // the one at the end.
        let (start, last) = (call.start(), call.last_start());
        if start > last || last > call.len() || last == call.len() && start < last {
            return PCRE2_ERROR_INTERNAL;
        }
        // Any limit turns back, as in `run_tries()`.
        let limit = call.limit();
        if limit <= u64::from(needs.spare) {
            return BAIL;
        }
        // Most matches have none of the options that the code looks at.
        const LOOKED_AT: u32 = PCRE2_NOTBOL
            | PCRE2_NOTEOL
            | PCRE2_NOTEMPTY
            | PCRE2_NOTEMPTY_ATSTART
            | PCRE2_ENDANCHORED
            | PCRE2_DOLLAR_ENDONLY
            | PCRE2_ALT_CIRCUMFLEX;
        let (moptions, poptions) = call.options();
        let flags = match (moptions | poptions) & LOOKED_AT {
            0 => 0,
            _ => bits(moptions, poptions, call.start() == call.start_offset()),
        };
        call.prepare(
            self.classes.as_ptr().cast(),
            flags,
            limit - u64::from(needs.spare) - 1,
        );
        // SAFETY: the memory has the code of such a function, as `new`
        // requires.
        let entry: unsafe extern "C" fn(*mut Ctx) -> i32 =
            unsafe { std::mem::transmute(self.mem.addr()) };
        #[cfg(test)]
        if let Some(more) = probe::STACK.get() {
            // SAFETY: as below.
            return unsafe { probe::run_short(entry, call.as_mut_ptr().cast(), needs, more) };
        }
        // SAFETY: the code reads and writes only the fields of a `Call`,
        // which are those of a `Ctx`, as checked above. Their pointers are
        // those of the slices that made the `Call`, with their lengths, and
        // of the classes of this code. The starts are checked above. Code
        // that pushes writes the words from `stack` to `stack_end` too,
        // which are a part of the slice of the captures that the `Call`
        // borrows. It has the words of a try there, as checked above, and
        // compares with the end before it takes more.
        unsafe { entry(call.as_mut_ptr().cast()) }
    }

    /// `Native::attempt()`.
    #[inline(always)]
    fn run_attempt(&self, at: &mut Attempt<'_>) -> i32 {
        #[cfg(test)]
        probe::ENTRIES.with(|n| n.set(n.get() + 1));
        // The code reads the subject up to the true end and tries starts
        // up to the last one without checks of its own in release builds,
        // and reads the code unit at each start but the one at the end.
        if at.start > at.last_start
            || at.last_start > at.subject.len()
            || at.last_start == at.subject.len() && at.start < at.last_start
            || at.true_end > at.subject.len()
            || at.frames.words().len() < at.base
        {
            return PCRE2_ERROR_INTERNAL;
        }
        self.run_tries(at)
    }
}

#[cfg(test)]
pub(crate) mod probe {
    use std::cell::Cell;

    use super::{Ctx, Needs, Word, ROOM};

    // The initializer is const, and the lint fires on it all the same.
    #[allow(clippy::missing_const_for_thread_local)]
    mod counter {
        use super::Cell;

        thread_local! {
            /// The calls of native code on this thread, which tests check
            /// to see that the code ran.
            pub(crate) static ENTRIES: Cell<usize> = const { Cell::new(0) };
            /// Those of them that left the search to the interpreter.
            pub(crate) static BAILS: Cell<usize> = const { Cell::new(0) };
            /// The words that the stack has past the need of the code, for
            /// a test of its end.
            pub(crate) static STACK: Cell<Option<usize>> = const { Cell::new(None) };
            /// The calls that ran out of such a stack.
            pub(crate) static SHORT: Cell<usize> = const { Cell::new(0) };
        }
    }

    pub(crate) use counter::{BAILS, ENTRIES, SHORT, STACK};

    const MARK: u64 = 0x5a5a_a5a5_1234_4321;

    /// Runs the code with a stack of its need and `more` words, and fails
    /// when it writes after them. Code that asks for more runs again with
    /// the whole stack.
    ///
    /// # Safety
    ///
    /// `entry` is the code that `needs` tells of, and `ctx` is ready for it.
    pub(super) unsafe fn run_short(
        entry: unsafe extern "C" fn(*mut Ctx) -> i32,
        ctx: *mut Ctx,
        needs: &Needs,
        more: usize,
    ) -> i32 {
        // SAFETY: the words from `buf` to `stack_end` are a slice that the
        // caller has borrowed for the call.
        unsafe {
            let (buf, whole) = ((*ctx).buf, (*ctx).stack_end);
            let base = ((*ctx).stack - buf as usize) / 8;
            let words = (whole - buf as usize) / 8;
            let end = (base + needs.reserve + more).min(words);
            for k in end..words {
                buf.add(k).write(MARK);
            }
            (*ctx).stack_end = buf as usize + 8 * end;
            let rc = entry(ctx);
            for k in end..words {
                assert!(buf.add(k).read() == MARK, "word {} after the end", k - end);
            }
            (*ctx).stack_end = whole;
            if rc != ROOM {
                return rc;
            }
            SHORT.set(SHORT.get() + 1);
            for k in 0..base {
                buf.cast::<Word>().add(k).write(Word::UNSET);
            }
            entry(ctx)
        }
    }
}
