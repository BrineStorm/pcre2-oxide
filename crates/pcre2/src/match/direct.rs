//! The direct way of a match with native code.
//!
//! A match that asks for nothing special runs the native code without the
//! match block and the state of the engine of the frames. What it takes
//! from the pattern is worked out once, when the pattern gets its native
//! code. Any other match, and one whose buffer of frames must grow, takes
//! the full way of `run_match()` from its beginning, which gives each
//! answer of the original. The direct way gives the same answers as that
//! way does with native code, only sooner.

use super::engine::{Frames, Results, MATCH_MATCH, MATCH_NOMATCH, READY_STEP, START_FRAMES_SIZE};
use super::frame::{unset_captures, HEADER_WORDS};
use super::native::{Attempt, Call, FrameStack, NativeCode};
use super::{GlobalSearch, StartSubject, StartUnits};
use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::consts::*;
use crate::context::MatchSettings;
use crate::internal::*;
use crate::match_data::{Outcome, Word, WORD_BYTES};
use crate::memory::Block;
use crate::newline::Newline;
use crate::reader;

/// The options of a match that the direct way knows. Any other option
/// takes the full way.
const OPTIONS: u32 = PCRE2_ANCHORED
    | PCRE2_ENDANCHORED
    | PCRE2_NOTBOL
    | PCRE2_NOTEOL
    | PCRE2_NOTEMPTY
    | PCRE2_NOTEMPTY_ATSTART
    | PCRE2_NO_UTF_CHECK;

/// What `Stack::room()` answers when the buffer would grow. The native code
/// passes it back, and the match takes the full way, which grows the
/// buffer and checks the heap limit.
const GROW: i32 = super::native::NATIVE_BAIL;

/// The words of captures that a match of code without a stack has room for.
const CAPTURES: usize = 16;

/// What a match on the direct way takes from its pattern.
#[derive(Debug)]
pub(crate) struct Direct {
    first: Option<(u32, u32)>,
    mapped: bool,
    required: Option<(u32, u32)>,
    startline: bool,
    newline: Newline,
    /// The characters that a pattern of one branch starts with, each with
    /// its other case when it has one.
    prefix: Box<[[u8; 2]]>,
    ovec_len: usize,
    frame_words: usize,
    /// The size in bytes of the first buffer of the frames.
    size: usize,
}

impl Direct {
    /// The plan of a pattern whose matches can take the direct way. A
    /// pattern with a start in the first line, one whose start may move
    /// past the LF of a CRLF, and one whose search skips runs that the
    /// native code does not, has none.
    pub(crate) fn of<U: CodeUnit>(re: RealCode<'_, U>, skips_runs: bool) -> Option<Direct> {
        let newline = Newline::from_convention(u32::from(re.newline_convention))?;
        if U::WIDTH != 8
            || skips_runs
            || re.overall_options & (PCRE2_UTF | PCRE2_FIRSTLINE) != 0
            || re.optimization_flags & PCRE2_OPTIM_START_OPTIMIZE == 0
            || re.flags & PCRE2_HASCRORLF == 0 && newline.may_be_crlf()
        {
            return None;
        }
        let units = StartUnits::of(re, false, re.overall_options & PCRE2_UCP != 0);
        let ovec_len = 2 * usize::from(re.top_bracket);
        let frame_words = HEADER_WORDS + ovec_len;
        Some(Direct {
            prefix: prefix(re),
            first: units.first,
            mapped: units.start_bits.is_some(),
            required: units.required,
            startline: units.startline,
            newline,
            ovec_len,
            frame_words,
            // As in `run_match()`, before a heap limit cuts it.
            size: (frame_words * WORD_BYTES * 10).max(START_FRAMES_SIZE),
        })
    }
}

impl Direct {
    /// Whether the subject has the characters of the prefix at `start`.
    #[inline]
    fn starts_at(&self, subject: &[u8], start: usize) -> bool {
        subject.get(start..).is_some_and(|rest| {
            rest.len() >= self.prefix.len()
                && self
                    .prefix
                    .iter()
                    .zip(rest)
                    .all(|(pair, &c)| pair[0] == c || pair[1] == c)
        })
    }
}

/// The characters at the start of a pattern of one branch, up to `MAX_PREFIX`.
fn prefix<U: CodeUnit>(re: RealCode<'_, U>) -> Box<[[u8; 2]]> {
    const MAX_PREFIX: usize = 8;
    let code = re.code;
    let mut chars = Vec::new();
    if code.len() <= 1 + U::LINK_SIZE
        || reader::op(code, 0) != OP_BRA
        || reader::op(code, reader::link(code, 1)) != OP_KET
    {
        return chars.into();
    }
    let mut at = 1 + U::LINK_SIZE;
    while chars.len() < MAX_PREFIX && at + 1 < code.len() {
        let Ok(c) = u8::try_from(code[at + 1].to_u32()) else {
            break;
        };
        match reader::op(code, at) {
            OP_CHAR => chars.push([c, c]),
            OP_CHARI => chars.push([
                c,
                re.tables
                    .get(FCC_OFFSET + usize::from(c))
                    .copied()
                    .unwrap_or(c),
            ]),
            _ => break,
        }
        at += 2;
    }
    chars.into()
}

/// The buffer of the frames, which does not grow on the direct way.
struct Stack<'m, B: Block<Word>> {
    frames: &'m mut B,
    grow_depth: usize,
}

impl<B: Block<Word>> FrameStack for Stack<'_, B> {
    fn words(&mut self) -> &mut [Word] {
        self.frames.ready_mut()
    }

    fn grow_depth(&self) -> usize {
        self.grow_depth
    }

    fn room(&mut self, depth: usize, top: usize, words: usize) -> Result<(), i32> {
        if depth > 0 && depth >= self.grow_depth {
            return Err(GROW);
        }
        // As in `MatcherFrames::room()`, the size of the buffer has room
        // for the points below the depth of growth.
        let need = top.saturating_add(words);
        self.frames.extend(need.saturating_add(READY_STEP));
        if self.frames.ready().len() < need {
            return Err(PCRE2_ERROR_INTERNAL);
        }
        Ok(())
    }
}

/// A match on the direct way, or nothing for one that takes the full way.
/// Its result is in `data` as after `run_match()`.
#[inline(never)]
#[allow(clippy::too_many_arguments)]
pub(super) fn run<U: CodeUnit, D: Frames + Results<U>>(
    re: &RealCode<'_, U>,
    native: &NativeCode,
    plan: &Direct,
    subject: &[U],
    start_offset: usize,
    options: u32,
    settings: &MatchSettings<'_, U>,
    data: &mut D,
    scan: &GlobalSearch,
) -> Option<i32> {
    let end = subject.len();
    let heap_limit = settings.heap_limit.min(re.limit_heap) as usize;
    // The native code counts neither the work nor the failures, and the
    // full way keeps such a match on the interpreter. It also gives the
    // errors of a bad offset limit.
    let bad_limit = settings.offset_limit != PCRE2_UNSET
        && (settings.offset_limit > end || re.overall_options & PCRE2_USE_OFFSET_LIMIT == 0);
    if options & !OPTIONS != 0
        || start_offset > end
        || bad_limit
        || settings.work_limit != u64::MAX
        || settings.interrupt.is_some()
        || settings.failure_memory.kibibytes != 0
        || scan.stream.is_some()
        || plan.size / 1024 > heap_limit
        || !native.fits(re)
    {
        return None;
    }
    let bytes = U::as_bytes(subject)?;
    if data.size() < plan.size && !data.renew(plan.size) {
        return None;
    }

    // (*NOTEMPTY) and (*NOTEMPTY_ATSTART) in the pattern, as in
    // `run_match()`.
    const SET: u32 = PCRE2_NOTEMPTY_SET | PCRE2_NE_ATST_SET;
    const NOTEMPTY: u32 = PCRE2_NOTEMPTY | PCRE2_NOTEMPTY_ATSTART;
    let original_options = options;
    let options = options | (re.flags & SET) >> (SET.trailing_zeros() - NOTEMPTY.trailing_zeros());

    data.release_subject();
    data.set_startchar(0);
    let size = data.size();
    let grow_depth = size
        .div_ceil(plan.frame_words * WORD_BYTES)
        .saturating_sub(1);
    let match_limit = settings.match_limit.min(re.limit_match);
    let depth_limit = settings.depth_limit.min(re.limit_depth);
    let starts = Starts {
        units: StartUnits {
            first: plan.first,
            start_bits: plan.mapped.then_some(&re.header.start_bitmap),
            required: plan.required,
            startline: plan.startline,
        },
        at: StartSubject {
            re: re.header,
            subject,
            end_subject: end,
            check_subject: 0,
            utf: false,
            partial: 0,
            newline: plan.newline,
        },
        plan,
        bytes,
        start_offset,
        // The last start, as `bumpalong_limit` of `run_match()`.
        limit: match settings.offset_limit {
            PCRE2_UNSET => end,
            limit => limit,
        },
        options,
        anchored: (re.overall_options | options) & PCRE2_ANCHORED != 0,
        look: !plan.prefix.is_empty() && match_limit > 1 && depth_limit > 1,
    };

    // Code that needs no stack takes all that it reads in one structure,
    // and the buffer of the frames stays as it is. It reaches no depth at
    // which the interpreter would make the buffer larger.
    if native.stackless().is_some_and(|most| most < grow_depth) && plan.ovec_len <= CAPTURES {
        let mut words = [Word::UNSET; CAPTURES];
        let mut call = Call::new(bytes, start_offset, re.tables, &mut words[..plan.ovec_len]);
        let limit = match_limit.min(depth_limit);
        let (rc, start) = starts.run(|first, last| {
            call.begin(first, last, (options, re.overall_options), limit);
            (native.quick(&mut call), call.start())
        });
        if rc == GROW {
            return None;
        }
        let (eptr, start_used, last_used) = call.ends();
        let captures = &words[..plan.ovec_len];
        let otop = (0..plan.ovec_len / 2)
            .rev()
            .find(|&c| captures[2 * c + 1] != Word::UNSET)
            .map_or(0, |c| 2 * c + 2);
        let ends = (eptr, otop, (start_used, last_used.max(eptr)));
        let outcome = finish(
            re,
            plan,
            data,
            (subject, start_offset, original_options),
            rc,
            start,
            ends,
            captures,
        );
        data.set(&outcome);
        return Some(outcome.rc);
    }

    let mut frames = data.take()?;
    if let Some(captures) = frames
        .extend(READY_STEP.max(plan.frame_words))
        .get_mut(..plan.ovec_len)
    {
        unset_captures(captures);
    }
    let mut stack = Stack {
        frames: &mut frames,
        grow_depth,
    };
    let mut attempt = Attempt {
        subject: bytes,
        true_end: end,
        start: start_offset,
        last_start: start_offset,
        start_offset,
        moptions: options,
        poptions: re.overall_options,
        tables: re.tables,
        nltype: plan.newline.nltype,
        nllen: plan.newline.nllen,
        nl: plan.newline.nl,
        match_limit,
        depth_limit,
        calls: 0,
        last_used: start_offset,
        start_used: start_offset,
        end: start_offset,
        otop: 0,
        base: plan.ovec_len,
        frames: &mut stack,
    };
    let (rc, start) = starts.run(|first, last| {
        attempt.start = first;
        attempt.last_start = last;
        attempt.calls = 0;
        attempt.last_used = first;
        attempt.start_used = first;
        (native.attempt(&mut attempt), attempt.start)
    });
    let (eptr, otop) = (attempt.end, attempt.otop);
    let used = (attempt.start_used, attempt.last_used.max(eptr));
    if rc == GROW {
        data.put(frames, size);
        return None;
    }
    let captures = frames.ready().get(..plan.ovec_len).unwrap_or_default();
    let outcome = finish(
        re,
        plan,
        data,
        (subject, start_offset, original_options),
        rc,
        start,
        (eptr, otop, used),
        captures,
    );
    data.put(frames, size);
    data.set(&outcome);
    Some(outcome.rc)
}

/// The loop of the starts of `run_match()`, for a match that the
/// conditions of `run()` leave plain.
struct Starts<'s, U: CodeUnit> {
    units: StartUnits<'s>,
    at: StartSubject<'s, U>,
    plan: &'s Direct,
    bytes: &'s [u8],
    start_offset: usize,
    limit: usize,
    options: u32,
    anchored: bool,
    look: bool,
}

impl<U: CodeUnit> Starts<'_, U> {
    /// Calls `tries` with each start that the optimizations of the start
    /// leave and the last start that it may try by itself. `tries` gives
    /// its result and the last start that it is done with. Gives the result
    /// and the start of the last try.
    #[inline(always)]
    fn run(&self, mut tries: impl FnMut(usize, usize) -> (i32, usize)) -> (i32, usize) {
        let (units, at) = (&self.units, &self.at);
        let (start_offset, anchored) = (self.start_offset, self.anchored);
        let end = self.bytes.len();
        let mut req_cu_ptr = None;
        let mut start = start_offset;
        let rc = loop {
            match units.skip(at, start, start_offset, anchored, end, &mut req_cu_ptr) {
                Some(next) => start = next,
                None => break MATCH_NOMATCH,
            }
            if !units.may_match(at, start, anchored, &mut req_cu_ptr) || start > self.limit {
                break MATCH_NOMATCH;
            }
            let single =
                anchored || self.options & PCRE2_NOTEMPTY_ATSTART != 0 && start == start_offset;
            let last = if single {
                start
            } else {
                units.same_until(at, start, req_cu_ptr).min(self.limit)
            };
            // A start where the characters of the pattern are not is left
            // without a call of the native code, as `fails_at_once()` does.
            // The original fails there in its first frame, under any limit
            // of two or more.
            if !self.look || self.plan.starts_at(self.bytes, start) {
                // A failed try may rule out the starts after the last one
                // that it may try, up to the end of a run it passed.
                let (rc, done) = tries(start, last);
                if done < start || done > end {
                    break PCRE2_ERROR_INTERNAL;
                }
                start = done;
                if rc != MATCH_NOMATCH {
                    break rc;
                }
            }
            start += 1;
            if anchored || start > end {
                break MATCH_NOMATCH;
            }
        };
        (rc, start)
    }
}

/// The result of a match on the direct way, as at the end of
/// `run_match()`, with the end of the match, the words of its captures that
/// are set and the positions that it looked at in `ends`.
#[allow(clippy::too_many_arguments)]
#[inline(always)]
fn finish<'s, U: CodeUnit, D: Results<U>>(
    re: &RealCode<'_, U>,
    plan: &Direct,
    data: &mut D,
    (subject, start_offset, options): (&'s [U], usize, u32),
    rc: i32,
    start: usize,
    (eptr, otop, used): (usize, usize, (usize, usize)),
    captures: &[Word],
) -> Outcome<'s, U> {
    let end = subject.len();
    let mut outcome = Outcome {
        rc,
        code_id: re.id(),
        mark: None,
        options,
        subject,
        start_offset,
        startchar: 0,
        used: None,
        dfa: false,
    };
    if rc == MATCH_MATCH {
        if eptr < start || eptr > end || otop > plan.ovec_len {
            outcome.rc = PCRE2_ERROR_INTERNAL;
        } else {
            // `run_native()` and the end of `run_match()`.
            let ovector = data.offsets();
            outcome.rc = if otop >= ovector.len() {
                0
            } else {
                (otop / 2 + 1) as i32
            };
            outcome.startchar = start;
            outcome.used = Some(used);
            for (to, from) in ovector.iter().skip(2).zip(captures) {
                to.set(from.whole());
            }
            let count = (plan.ovec_len + 2).min(ovector.len() & !1);
            if let [first, second, ..] = ovector {
                first.set(start);
                second.set(eptr);
            }
            for slot in ovector.iter().take(count).skip(otop + 2) {
                slot.set(PCRE2_UNSET);
            }
        }
    } else if rc == MATCH_NOMATCH {
        outcome.rc = PCRE2_ERROR_NOMATCH;
    }
    outcome
}
