//! The hook for native code that runs a try of a match.
//!
//! A crate with a code generator turns the `Program` of a pattern into
//! native code and gives it to the pattern as a `Native`. `pcre2_match()`
//! then runs the tries with it, in place of `match()` of pcre2_match.c. The
//! native code goes on by itself from one start position to the next where
//! only the first code unit can rule a start out. The other optimizations of
//! the start and the vector of offsets stay here. A match that the native
//! code does not cover, such as a partial one, runs in the engine of the
//! frames.
//!
//! The native code keeps its backtracking points in the buffer of the
//! frames and counts them as the frames of the original, so the match
//! limit, the depth limit and the heap limit stop it where they stop the
//! original.

use super::direct::Direct;
use super::engine::{Frames, Matcher, Results, READY_STEP};
use super::program::{Fit, Program};
use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::consts::*;
use crate::internal::TABLES_LENGTH;
use crate::match_data::{Word, WORD_BYTES};
use crate::memory::Block;

/// The result of a try that matched.
pub const NATIVE_MATCH: i32 = super::engine::MATCH_MATCH;

/// The result of a try that failed.
pub const NATIVE_NOMATCH: i32 = super::engine::MATCH_NOMATCH;

/// Native code of a pattern. A pattern stays shareable between threads and
/// safe across a panic with it, as it is without.
pub trait Native: Send + Sync + std::panic::UnwindSafe + std::panic::RefUnwindSafe {
    /// A try at the start position of `at`, and when it fails, at the ones
    /// after it up to `at.last_start`, or up to an earlier one. Leaves the
    /// last start that is done with in `at.start`. Returns `NATIVE_MATCH`
    /// with the end of the match in `at.end` and the captures at the start
    /// of the buffer, `NATIVE_NOMATCH`, or a negative error code. The
    /// captures are unset at the start of a try, and a try that fails
    /// leaves them unset. The counters of `at` are those of its last try.
    fn attempt(&self, at: &mut Attempt<'_>) -> i32;

    /// Whether the code runs only on the direct way, where it can turn
    /// back to the interpreter.
    fn short_only(&self) -> bool {
        false
    }
}

/// Native code with what it takes from its pattern.
pub struct NativeCode {
    fit: Fit,
    skips_runs: bool,
    short_only: bool,
    /// The plan of the direct way, which the pattern gives it.
    direct: Option<Direct>,
    native: Box<dyn Native>,
}

impl NativeCode {
    /// Native code made from `program`.
    pub fn new(program: &Program, native: Box<dyn Native>) -> NativeCode {
        NativeCode {
            fit: program.fit(),
            skips_runs: program.skips_runs(),
            short_only: native.short_only(),
            direct: None,
            native,
        }
    }

    /// Works out the plan of the direct way for the pattern of the code.
    pub(crate) fn plan<U: CodeUnit>(&mut self, re: RealCode<'_, U>) {
        self.direct = Direct::of(re, self.skips_runs);
    }

    /// The plan of the direct way, if the matches of the pattern can take it.
    #[inline]
    pub(crate) fn direct(&self) -> Option<&Direct> {
        self.direct.as_ref()
    }

    /// A try of the native code.
    #[inline]
    pub(crate) fn attempt(&self, at: &mut Attempt<'_>) -> i32 {
        self.native.attempt(at)
    }

    /// Whether the native code still fits the pattern.
    #[inline]
    pub(crate) fn fits<U: CodeUnit>(&self, re: &RealCode<'_, U>) -> bool {
        self.fit.fits(re)
    }

    /// Whether a search skips runs that the native code does not. The
    /// native code then tries one start at a time, so that the search can
    /// skip.
    #[inline]
    pub(crate) fn skips_runs(&self) -> bool {
        self.skips_runs
    }

    /// Whether the long way leaves the code to the interpreter.
    #[inline]
    pub(crate) fn short_only(&self) -> bool {
        self.short_only
    }
}

impl std::fmt::Debug for NativeCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NativeCode")
            .field("fit", &self.fit)
            .finish_non_exhaustive()
    }
}

/// The options of a match that the native code leaves to the engine of the
/// frames.
pub(crate) const NOT_NATIVE: u32 = PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT | PCRE2_NO_JIT;

/// A try at a start position, and what the native code reports back.
pub struct Attempt<'a> {
    /// The subject up to its end. Native code runs outside the scans of
    /// substrings, so it is the whole subject.
    pub subject: &'a [u8],
    /// The true end of the subject, where `$` and `\Z` look. It is never
    /// past the end of `subject`, or the try fails with an internal error.
    pub true_end: usize,
    /// The start position of the try.
    pub start: usize,
    /// The last start position that the native code may try by itself,
    /// before the end of the subject when it is after `start`. Up to it a
    /// start whose code unit is not one of `Program::first()` fails.
    pub last_start: usize,
    /// The start offset of the match, where `\G` matches.
    pub start_offset: usize,
    /// The options of the match.
    pub moptions: u32,
    /// The options of the pattern.
    pub poptions: u32,
    /// The character tables of the pattern.
    pub tables: &'a [u8; TABLES_LENGTH],
    /// One of the `NLTYPE_` values.
    pub nltype: u32,
    /// The length of a fixed newline.
    pub nllen: usize,
    /// The code units of a fixed newline.
    pub nl: [u8; 2],
    /// The match limit.
    pub match_limit: u32,
    /// The depth limit.
    pub depth_limit: u32,
    /// The frames counted against the match limit, the try's own included
    /// when it returns.
    pub calls: u32,
    /// The furthest position that the try looked at.
    pub last_used: usize,
    /// The earliest position that the try looked at, which `\b` moves
    /// before the start.
    pub start_used: usize,
    /// The end of the match.
    pub end: usize,
    /// The words of the captures that are set, as `offset_top` of a frame.
    pub otop: usize,
    /// The words of the captures at the start of the buffer.
    pub base: usize,
    /// The buffer of the frames.
    pub frames: &'a mut dyn FrameStack,
}

/// The buffer of the frames, for the points of the native code.
pub trait FrameStack {
    /// The words of the buffer that are ready, the captures first.
    fn words(&mut self) -> &mut [Word];

    /// The depth of points from which the next one makes the buffer
    /// larger, where the frame after it would pass the end of the buffer
    /// of the original, pcre2_match.c, `match()` at the top of its loop.
    fn grow_depth(&self) -> usize;

    /// Makes the room for `words` words at `top`, and grows the buffer
    /// when a point at `depth` reaches `grow_depth()`. A depth of 0 is the
    /// record of a capture, which is no point. The words in use are the
    /// first `top` ones. Fails with the error of the heap limit or of
    /// memory.
    fn room(&mut self, depth: usize, top: usize, words: usize) -> Result<(), i32>;
}

/// The buffer of a match as the native code sees it.
pub(crate) struct MatcherFrames<'m, 'a, U: CodeUnit, D: Frames + Results<U>> {
    pub matcher: &'m mut Matcher<'a, U, D>,
    pub frames: &'m mut D::Buffer,
}

impl<U: CodeUnit, D: Frames + Results<U>> FrameStack for MatcherFrames<'_, '_, U, D> {
    fn words(&mut self) -> &mut [Word] {
        self.frames.ready_mut()
    }

    fn grow_depth(&self) -> usize {
        let frame_size = self.matcher.frame_words.saturating_mul(WORD_BYTES).max(1);
        self.matcher
            .heapframes_size
            .div_ceil(frame_size)
            .saturating_sub(1)
    }

    fn room(&mut self, depth: usize, top: usize, words: usize) -> Result<(), i32> {
        if depth > 0 && depth >= self.grow_depth() {
            let n = depth.saturating_mul(self.matcher.frame_words);
            self.matcher.grow_with(self.frames, n, top)?;
        }
        // The points of a depth take no more room than the frames of the
        // original, so the size of the buffer always has it.
        let need = top.saturating_add(words);
        self.frames.extend(need.saturating_add(READY_STEP));
        if self.frames.ready().len() < need {
            return Err(PCRE2_ERROR_INTERNAL);
        }
        Ok(())
    }
}

impl<U: CodeUnit, D: Frames + Results<U>> Matcher<'_, U, D> {
    /// A try at `start_match` with native code, in place of `run()`, and
    /// tries at the starts after it up to `last_start`. `start_match` gets
    /// the start of the last one. The captures in the first `ovec_len`
    /// words of the buffer are unset.
    pub(crate) fn run_native(
        &mut self,
        native: &NativeCode,
        frames: &mut D::Buffer,
        start_match: &mut usize,
        last_start: usize,
    ) -> i32 {
        let first_start = *start_match;
        let (re, subject) = (self.re, self.subject);
        let end = self.mb.end_subject;
        let Some(subject) = U::as_bytes(subject).and_then(|s| s.get(..end)) else {
            return PCRE2_ERROR_INTERNAL;
        };
        let mb = &self.mb;
        let nl = mb.newline;
        let mut at = Attempt {
            subject,
            true_end: mb.true_end_subject,
            start: first_start,
            last_start,
            start_offset: mb.start_offset,
            moptions: mb.moptions,
            poptions: mb.poptions,
            tables: re.tables,
            nltype: nl.nltype,
            nllen: nl.nllen,
            nl: nl.nl,
            match_limit: mb.match_limit,
            depth_limit: mb.match_limit_depth,
            calls: mb.match_call_count,
            last_used: mb.last_used_ptr,
            start_used: mb.start_used_ptr,
            end: first_start,
            otop: 0,
            base: self.ovec_len,
            frames: &mut MatcherFrames {
                matcher: self,
                frames,
            },
        };
        let rc = native.native.attempt(&mut at);
        let (calls, last_used, start_used, eptr, otop) =
            (at.calls, at.last_used, at.start_used, at.end, at.otop);
        let start = at.start;
        if start < first_start || start > last_start {
            return PCRE2_ERROR_INTERNAL;
        }
        *start_match = start;
        let mb = &mut self.mb;
        mb.match_call_count = calls;
        mb.last_used_ptr = last_used;
        mb.start_used_ptr = start_used;
        if rc != NATIVE_MATCH {
            return rc;
        }
        if eptr < start || eptr > end || otop > self.ovec_len {
            return PCRE2_ERROR_INTERNAL;
        }

        // pcre2_match.c, OP_END, as `end()` has it.
        mb.end_match_ptr = eptr;
        mb.end_offset_top = otop;
        mb.mark = None;
        mb.last_used_ptr = last_used.max(eptr);
        let top_bracket = usize::from(re.top_bracket);
        let ovector = self.data.offsets();
        let captures = frames.ready().get(..self.ovec_len).unwrap_or_default();
        for (to, from) in ovector.iter().skip(2).zip(captures) {
            to.set(from.whole());
        }
        let count = 2 * (top_bracket + 1).min(ovector.len() / 2);
        if let [first, second, ..] = ovector {
            first.set(start);
            second.set(eptr);
        }
        for slot in ovector.iter().take(count).skip(otop + 2) {
            slot.set(PCRE2_UNSET);
        }
        NATIVE_MATCH
    }
}
