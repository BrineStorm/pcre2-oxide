//! The call into the native code of a pattern and the call back from it.
//!
//! A call passes the native code one `Ctx`, which has what the code reads
//! and the counters it writes back. The code calls back into Rust only to
//! make room in the buffer of the frames.

use std::ffi::c_void;
use std::mem::offset_of;
use std::ptr;

use pcre2_oxide::raw::internal::{Attempt, Native};
use pcre2_oxide::raw::{
    PCRE2_DOLLAR_ENDONLY, PCRE2_ENDANCHORED, PCRE2_ERROR_INTERNAL, PCRE2_NOTBOL, PCRE2_NOTEMPTY,
    PCRE2_NOTEMPTY_ATSTART, PCRE2_NOTEOL,
};

use crate::exec::ExecMemory;

/// The words of a backtracking point in the buffer of the frames.
pub(crate) const REC: usize = 4;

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

/// The callback that makes room for a record at `top`, at a depth of
/// points, or 0 for the record of a capture: `room(ctx, depth, top)`.
/// Returns 0, or the error that ends the match.
pub(crate) type Room = extern "C" fn(*mut Ctx, usize, usize) -> i32;

/// What a call passes to the native code, and the state of its try that the
/// code rarely needs, which leaves the registers to the rest. Every field is a word, so the
/// offsets are the same on every target.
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
    /// The buffer of the frames and its ready words. The code reads both
    /// again after each call of `room`.
    pub buf: *mut u64,
    pub cap: usize,
    /// The depth of points at which the next one calls `room`, the lower
    /// of the depth of growth and the depth limit.
    pub hot_limit: usize,
    /// The words of the captures at the start of the buffer.
    pub base: usize,
    pub match_limit: u64,
    pub depth_limit: u64,
    /// The `F_` bits.
    pub flags: u64,
    /// The frames counted against the match limit.
    pub calls: u64,
    /// The furthest and the earliest positions that the try looked at.
    pub last_used: usize,
    pub start_used: usize,
    /// The end of a match and the words of its captures that are set.
    pub end: usize,
    pub otop: usize,
    /// The points on the buffer.
    pub depth: usize,
    /// The record of the innermost group, or `usize::MAX`.
    pub group: usize,
    /// The words of the point that backtracking popped.
    pub rec_eptr: usize,
    pub rec_aux: usize,
    pub rec_group: usize,
    pub room: Room,
    /// The `Attempt` of the try, for `room`.
    pub attempt: *mut c_void,
}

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
    pub const CAP: i32 = at(offset_of!(Ctx, cap));
    pub const HOT_LIMIT: i32 = at(offset_of!(Ctx, hot_limit));
    pub const BASE: i32 = at(offset_of!(Ctx, base));
    pub const MATCH_LIMIT: i32 = at(offset_of!(Ctx, match_limit));
    pub const DEPTH_LIMIT: i32 = at(offset_of!(Ctx, depth_limit));
    pub const FLAGS: i32 = at(offset_of!(Ctx, flags));
    pub const CALLS: i32 = at(offset_of!(Ctx, calls));
    pub const LAST_USED: i32 = at(offset_of!(Ctx, last_used));
    pub const START_USED: i32 = at(offset_of!(Ctx, start_used));
    pub const END: i32 = at(offset_of!(Ctx, end));
    pub const OTOP: i32 = at(offset_of!(Ctx, otop));
    pub const DEPTH: i32 = at(offset_of!(Ctx, depth));
    pub const GROUP: i32 = at(offset_of!(Ctx, group));
    pub const REC_EPTR: i32 = at(offset_of!(Ctx, rec_eptr));
    pub const REC_AUX: i32 = at(offset_of!(Ctx, rec_aux));
    pub const REC_GROUP: i32 = at(offset_of!(Ctx, rec_group));
    pub const ROOM: i32 = at(offset_of!(Ctx, room));
}

/// The native code of a pattern and the data that it reads.
pub(crate) struct JitCode {
    mem: ExecMemory,
    classes: Box<[[u8; 32]]>,
}

impl JitCode {
    /// # Safety
    ///
    /// `mem` has the code of a function `extern "C" fn(*mut Ctx) -> i32`
    /// that the emitter made from a program with `classes`. The code reads
    /// and writes only through the pointers of its `Ctx`, inside the
    /// lengths that the `Ctx` gives.
    pub(crate) unsafe fn new(mem: ExecMemory, classes: Box<[[u8; 32]]>) -> JitCode {
        JitCode { mem, classes }
    }
}

impl Native for JitCode {
    fn attempt(&self, at: &mut Attempt<'_>) -> i32 {
        let depth_limit = at.depth_limit as usize;
        let hot_limit = at.frames.grow_depth().min(depth_limit);
        // The code reads the subject up to the true end and tries starts
        // up to the last one without checks of its own in release builds.
        if at.start > at.last_start
            || at.last_start > at.subject.len()
            || at.true_end > at.subject.len()
        {
            return PCRE2_ERROR_INTERNAL;
        }
        let words = at.frames.words();
        if words.len() < at.base {
            return PCRE2_ERROR_INTERNAL;
        }
        let (buf, cap) = (words.as_mut_ptr().cast::<u64>(), words.len());

        let empty_fails = at.moptions & PCRE2_NOTEMPTY != 0
            || (at.moptions & PCRE2_NOTEMPTY_ATSTART != 0 && at.start == at.start_offset);
        let bits = [
            (at.moptions & PCRE2_NOTBOL != 0, F_NOTBOL),
            (at.moptions & PCRE2_NOTEOL != 0, F_NOTEOL),
            (at.poptions & PCRE2_DOLLAR_ENDONLY != 0, F_DOLLAR_ENDONLY),
            (empty_fails, F_EMPTY_FAILS),
            (
                (at.moptions | at.poptions) & PCRE2_ENDANCHORED != 0,
                F_END_ANCHORED,
            ),
        ];
        let flags = bits.iter().filter(|(on, _)| *on).fold(0, |f, (_, b)| f | b);

        let mut ctx = Ctx {
            subject: at.subject.as_ptr(),
            len: at.subject.len(),
            true_end: at.true_end,
            start: at.start,
            last_start: at.last_start,
            start_offset: at.start_offset,
            tables: at.tables.as_ptr(),
            classes: self.classes.as_ptr().cast(),
            buf,
            cap,
            hot_limit,
            base: at.base,
            match_limit: u64::from(at.match_limit),
            depth_limit: u64::from(at.depth_limit),
            flags,
            calls: u64::from(at.calls),
            last_used: at.last_used,
            start_used: at.start_used,
            end: at.start,
            otop: 0,
            depth: 0,
            group: usize::MAX,
            rec_eptr: 0,
            rec_aux: 0,
            rec_group: 0,
            room,
            attempt: ptr::from_mut(at).cast(),
        };
        // SAFETY: the memory has the code of such a function, as `new`
        // requires.
        let entry: unsafe extern "C" fn(*mut Ctx) -> i32 =
            unsafe { std::mem::transmute(self.mem.addr()) };
        // SAFETY: the code reads and writes only through the `Ctx`. Its
        // pointers are those of the subject, the tables, the classes and
        // the ready words of the buffer with their lengths, which stay
        // valid until the code calls `room`, and it reads them again after
        // that. Nothing else uses the `Attempt` while the code runs.
        let rc = unsafe { entry(&mut ctx) };

        let Ok(calls) = u32::try_from(ctx.calls) else {
            return PCRE2_ERROR_INTERNAL;
        };
        at.start = ctx.start;
        at.calls = calls;
        at.last_used = ctx.last_used;
        at.start_used = ctx.start_used;
        at.end = ctx.end;
        at.otop = ctx.otop;
        rc
    }
}

/// Makes the room for a point at `top`, and grows the buffer when the
/// point at `depth` reaches the depth of growth.
extern "C" fn room(ctx: *mut Ctx, depth: usize, top: usize) -> i32 {
    // SAFETY: the native code passes the `Ctx` that `attempt` made, which
    // lives across the call, and nothing else uses it until the call
    // returns.
    let ctx = unsafe { &mut *ctx };
    // SAFETY: the `Ctx` points to the `Attempt` of the try, which nothing
    // else uses while the native code runs.
    let at = unsafe { &mut *ctx.attempt.cast::<Attempt<'_>>() };
    if let Err(rc) = at.frames.room(depth, top, REC) {
        return rc;
    }
    ctx.hot_limit = at.frames.grow_depth().min(ctx.depth_limit as usize);
    let words = at.frames.words();
    ctx.buf = words.as_mut_ptr().cast();
    ctx.cap = words.len();
    0
}
