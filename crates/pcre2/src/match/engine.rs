//! One match attempt at one start position, `match()` of pcre2_match.c.
//!
//! The original keeps its backtracking points in a vector of frames on the
//! heap instead of the stack. `RMATCH` adds a frame and goes on with the
//! code of a group or with the rest of the pattern. `RRETURN` drops back
//! to an earlier frame and jumps to the place after the `RMATCH` that made
//! the frame after it. Here an opcode returns a `Step`. `Step::Recurse`
//! from `rmatch()` makes the new frame and notes in the current one where it resumes, and
//! `resume()` takes the work up there when the new frame returns.

use crate::code_unit::CodeUnit;
use crate::compile::RealCode;
use crate::consts::*;
use crate::internal::*;
use crate::newline::{Newline, NLTYPE_FIXED};
use crate::reader;

/// The results of `match()` and of its inner steps. The negative ones pass
/// a backtracking verb up to the level that handles it.
pub(crate) const MATCH_MATCH: i32 = 1;
pub(crate) const MATCH_NOMATCH: i32 = 0;
pub(crate) const MATCH_ACCEPT: i32 = -999;
pub(crate) const MATCH_KETRPOS: i32 = -998;
pub(crate) const MATCH_COMMIT: i32 = -997;
pub(crate) const MATCH_PRUNE: i32 = -996;
pub(crate) const MATCH_SKIP: i32 = -995;
pub(crate) const MATCH_SKIP_ARG: i32 = -994;
pub(crate) const MATCH_THEN: i32 = -993;

/// The kinds of frames that start a group. The low 16 bits have the number
/// of a capture group or of a called group.
pub(crate) const GF_CAPTURE: u32 = 0x0001_0000;
pub(crate) const GF_NOCAPTURE: u32 = 0x0002_0000;
pub(crate) const GF_CONDASSERT: u32 = 0x0003_0000;
pub(crate) const GF_RECURSE: u32 = 0x0004_0000;
pub(crate) const GF_IDMASK: u32 = 0xffff_0000;
pub(crate) const GF_DATAMASK: u32 = 0x0000_ffff;

/// The current recursion when the match is in none.
pub(crate) const RECURSE_UNSET: u32 = u32::MAX;

/// The places where a frame resumes after `RMATCH`, with the numbers of
/// the original.
pub(crate) const RM1: u8 = 1;
pub(crate) const RM2: u8 = 2;
pub(crate) const RM3: u8 = 3;
pub(crate) const RM4: u8 = 4;
pub(crate) const RM5: u8 = 5;
pub(crate) const RM6: u8 = 6;
pub(crate) const RM7: u8 = 7;
pub(crate) const RM8: u8 = 8;
pub(crate) const RM9: u8 = 9;
pub(crate) const RM10: u8 = 10;
pub(crate) const RM11: u8 = 11;
pub(crate) const RM12: u8 = 12;
pub(crate) const RM13: u8 = 13;
pub(crate) const RM14: u8 = 14;
pub(crate) const RM15: u8 = 15;
pub(crate) const RM16: u8 = 16;
pub(crate) const RM17: u8 = 17;
pub(crate) const RM18: u8 = 18;
pub(crate) const RM19: u8 = 19;
pub(crate) const RM20: u8 = 20;
pub(crate) const RM21: u8 = 21;
pub(crate) const RM22: u8 = 22;
pub(crate) const RM23: u8 = 23;
pub(crate) const RM24: u8 = 24;
pub(crate) const RM25: u8 = 25;
pub(crate) const RM26: u8 = 26;
pub(crate) const RM27: u8 = 27;
pub(crate) const RM28: u8 = 28;
pub(crate) const RM29: u8 = 29;
pub(crate) const RM30: u8 = 30;
pub(crate) const RM31: u8 = 31;
pub(crate) const RM32: u8 = 32;
pub(crate) const RM33: u8 = 33;
pub(crate) const RM34: u8 = 34;
pub(crate) const RM35: u8 = 35;
pub(crate) const RM36: u8 = 36;
pub(crate) const RM37: u8 = 37;
pub(crate) const RM38: u8 = 38;
pub(crate) const RM39: u8 = 39;
pub(crate) const RM100: u8 = 100;
pub(crate) const RM101: u8 = 101;
pub(crate) const RM102: u8 = 102;
pub(crate) const RM103: u8 = 103;
pub(crate) const RM200: u8 = 200;
pub(crate) const RM201: u8 = 201;
pub(crate) const RM202: u8 = 202;
pub(crate) const RM203: u8 = 203;
pub(crate) const RM204: u8 = 204;
pub(crate) const RM205: u8 = 205;
pub(crate) const RM206: u8 = 206;
pub(crate) const RM207: u8 = 207;
pub(crate) const RM208: u8 = 208;
pub(crate) const RM209: u8 = 209;
pub(crate) const RM210: u8 = 210;
pub(crate) const RM211: u8 = 211;
pub(crate) const RM212: u8 = 212;
pub(crate) const RM213: u8 = 213;
pub(crate) const RM214: u8 = 214;
pub(crate) const RM215: u8 = 215;
pub(crate) const RM216: u8 = 216;
pub(crate) const RM217: u8 = 217;
pub(crate) const RM218: u8 = 218;
pub(crate) const RM219: u8 = 219;
pub(crate) const RM220: u8 = 220;
pub(crate) const RM221: u8 = 221;
pub(crate) const RM222: u8 = 222;
pub(crate) const RM223: u8 = 223;
pub(crate) const RM224: u8 = 224;

/// The size of a frame in the 64-bit build of the original before its
/// vector of offsets, `offsetof(heapframe, ovector)`, as the library of the
/// original for Windows reports it. The heap limit counts frames with the
/// sizes of the original. The output of the heap test, which depends on
/// the environment, has 128.
pub(crate) const FRAME_HEADER_SIZE: usize = 120;
/// The least size of the vector of frames, `START_FRAMES_SIZE`.
pub(crate) const START_FRAMES_SIZE: usize = 20480;

/// The fields in which an opcode keeps its state over `RMATCH`, the union
/// `fields` of `heapframe`. A new frame does not take them over.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Locals {
    /// The position in the subject where a repeat started.
    pub start_eptr: usize,
    /// A position in the code, such as the repeated character or the map of
    /// a class.
    pub ptr: usize,
    /// A length, such as the way to the second branch of a conditional
    /// group.
    pub size: usize,
    /// The least and the greatest count of a repeat. A minimizing repeat
    /// counts up in `min`.
    pub min: u32,
    pub max: u32,
    /// A repeated character and its other case. For a character of several
    /// code units the other case is kept as its UTF-8 bytes.
    pub c: u32,
    pub oc: u32,
    /// The kind of frame that a group loop gives to the frames of its
    /// branches.
    pub frame_type: u32,
    /// Small values, such as the lengths of a character and of its other
    /// case, `byte1` and `byte2` of the original.
    pub byte1: u8,
    pub byte2: u8,
    /// The end of the subject, the distance from it to the true end and
    /// the options of the match outside a scan of a substring, which works
    /// on a captured part of the subject.
    pub saved_end_subject: usize,
    pub true_end_extra: usize,
    pub saved_moptions: u32,
}

/// A backtracking frame, `heapframe` of the original.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Frame {
    /// The position in the code.
    pub ecode: usize,
    /// The number of frames to go back on `RRETURN`.
    pub back_frame: usize,
    /// The index of this frame in the vector.
    pub rdepth: u32,
    /// The kind of group that this frame starts, or 0.
    pub group_frame_type: u32,
    /// Where this frame resumes after `RMATCH`.
    pub return_id: u8,
    /// The opcode that this frame works on.
    pub op: u8,
    pub locals: Locals,

    // A new frame starts with a copy of the fields from here on and of the
    // vector of offsets.
    /// The position in the subject.
    pub eptr: usize,
    /// The start of the match, which `\K` can move.
    pub start_match: usize,
    /// The position of the name of the most recent mark in the code.
    pub mark: Option<usize>,
    /// The last character used when a recursion started.
    pub recurse_last_used: usize,
    /// The number of the group of the innermost recursion.
    pub current_recurse: u32,
    /// The number of the most recent capture.
    pub capture_last: u32,
    /// The index of the frame that started the innermost open group, or
    /// `PCRE2_UNSET`.
    pub last_group_offset: usize,
    /// The count of offsets in the vector of this frame that are in use.
    pub offset_top: usize,
}

impl Frame {
    /// Takes over the fields that the original copies into a new frame.
    pub(crate) fn copy_tail(&mut self, from: &Frame) {
        self.eptr = from.eptr;
        self.start_match = from.start_match;
        self.mark = from.mark;
        self.recurse_last_used = from.recurse_last_used;
        self.current_recurse = from.current_recurse;
        self.capture_last = from.capture_last;
        self.last_group_offset = from.last_group_offset;
        self.offset_top = from.offset_top;
    }
}

/// What an opcode leaves for the engine to do. `Err` returns from the
/// match at once with its code, which is a result or an error, as a direct
/// return from `match()` of the original does.
pub(crate) enum Step {
    /// Go on with the opcode at the code position of the current frame.
    Next,
    /// `RMATCH`, made by `Matcher::rmatch()`, which keeps its arguments
    /// in the matcher. The step stays small enough to be returned in a
    /// register, which matters for each opcode.
    Recurse,
    /// `RRETURN`. The frame gives its result back to the frame before.
    Return(i32),
}

pub(crate) type Outcome = Result<Step, i32>;

/// The arguments of `RMATCH`. A new frame goes on at `ecode`, with a group
/// frame type or 0, and the current frame resumes at `rm` when it returns.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct Rmatch {
    pub ecode: usize,
    /// The subject position at which the new frame starts, when its simple
    /// opcodes were run already. `PCRE2_UNSET` leaves the position of the
    /// current frame.
    pub eptr: usize,
    pub rm: u8,
    pub group: u32,
}

/// The data that does not change between the frames of a match,
/// `match_block` of the original.
#[derive(Debug, Clone)]
pub(crate) struct MatchBlock {
    pub heap_limit: u32,
    pub match_limit: u32,
    pub match_limit_depth: u32,
    /// The count of frames made so far.
    pub match_call_count: u32,
    /// The match reached the end of the subject, for partial matching.
    pub hitend: bool,
    /// The pattern has (*THEN).
    pub hasthen: bool,
    /// An empty string may give a hard partial match.
    pub allowemptypartial: bool,
    /// `\K` may stand in a lookaround.
    pub allowlookaroundbsk: bool,
    pub start_offset: usize,
    /// The count of offsets in use at the end of a match.
    pub end_offset_top: usize,
    /// 0 for no partial matching, 1 for soft, 2 for hard.
    pub partial: u16,
    pub bsr_convention: u16,
    /// The start of the part of the subject that was checked for UTF. A
    /// lookbehind cannot go back further.
    pub check_subject: usize,
    /// The end of the subject that the match may use.
    pub end_subject: usize,
    /// The real end of the subject.
    pub true_end_subject: usize,
    /// The position at the end of a match.
    pub end_match_ptr: usize,
    /// The earliest and the latest character that the match looked at.
    pub start_used_ptr: usize,
    pub last_used_ptr: usize,
    /// The mark for a match and for a failed match.
    pub mark: Option<usize>,
    pub nomatch_mark: Option<usize>,
    /// The code position of the verb that a backtrack passes back.
    pub verb_ecode_ptr: usize,
    /// The position in the subject that (*SKIP) passes back.
    pub verb_skip_ptr: usize,
    /// The position in the code of the name that (*SKIP:NAME) passes back.
    /// The original keeps it in the same field as the position.
    pub verb_skip_name: usize,
    /// The group of the innermost recursion when a verb passed its code
    /// back.
    pub verb_current_recurse: u32,
    /// The options of the match and of the pattern.
    pub moptions: u32,
    pub poptions: u32,
    pub skip_arg_count: u32,
    pub ignore_skip_arg: u32,
    pub newline: Newline,
    /// The flags for the next callout.
    pub callout_flags: u32,
}

/// One match of a pattern against a subject. It keeps the frames and the
/// match block over the attempts at all start positions.
pub(crate) struct Matcher<'a, U: CodeUnit = u8> {
    /// The pattern. A copy of the view here makes the start of each match
    /// slower by a few nanoseconds.
    pub re: &'a RealCode<'a, U>,
    /// The compiled code. Positions in the code index it.
    pub code: &'a [U],
    pub subject: &'a [U],
    pub mb: MatchBlock,
    pub utf: bool,
    pub ucp: bool,
    /// The vector of frames and the vectors of offsets of the frames, of
    /// `ovec_len` entries each.
    pub frames: Vec<Frame>,
    pub ovectors: Vec<usize>,
    pub ovec_len: usize,
    /// The index of the current frame.
    pub f: usize,
    /// The size of a frame in the original, in bytes.
    pub frame_size: usize,
    /// The size of the vector of frames in the original, in bytes.
    pub heapframes_size: usize,
    /// The frames below this index have room in the heap of the original
    /// and in the vectors of the port, so that a new frame below it needs
    /// one test. `make_room()` moves it up.
    pub frames_ready: usize,
    /// The offsets that a match passes back to the caller.
    pub ovector: &'a mut [usize],
    /// The frame of an (*ACCEPT) in an assertion, with its captures.
    pub assert_accept_frame: Option<usize>,
    /// The end of the branch before the closing of a group.
    pub branch_end: Option<usize>,
    /// The arguments of the last `Step::Recurse`.
    pub rmatch: std::cell::Cell<Rmatch>,
    /// The callout function of the match context, the part of the subject
    /// that callouts see and the start of the current try.
    pub callout: Option<&'a super::callout::CalloutFn<U>>,
    pub callout_subject_length: usize,
    pub callout_start_match: usize,
    /// The offsets that a callout gets, kept from one callout to the next
    /// so that a callout allocates nothing.
    pub callout_offsets: Vec<usize>,
}

impl<U: CodeUnit> Matcher<'_, U> {
    /// The current frame.
    /// `RMATCH`. A new frame goes on at `ecode`, with a group frame type
    /// or 0, and the current frame resumes at `rm` when it returns.
    #[inline(always)]
    pub fn rmatch(&self, ecode: usize, rm: u8, group: u32) -> Step {
        self.rmatch.set(Rmatch {
            ecode,
            eptr: PCRE2_UNSET,
            rm,
            group,
        });
        Step::Recurse
    }

    /// `RMATCH` after `frame_start()` ran the simple opcodes at the start
    /// of the new frame, to the positions after them.
    #[inline(always)]
    pub fn rmatch_at(&self, (ecode, eptr): (usize, usize), rm: u8, group: u32) -> Step {
        self.rmatch.set(Rmatch {
            ecode,
            eptr,
            rm,
            group,
        });
        Step::Recurse
    }

    #[inline(always)]
    pub fn fr(&self) -> &Frame {
        &self.frames[self.f]
    }

    #[inline(always)]
    pub fn fm(&mut self) -> &mut Frame {
        &mut self.frames[self.f]
    }

    /// The range of the vector of offsets of a frame.
    pub fn ovec(&self, frame: usize) -> std::ops::Range<usize> {
        frame * self.ovec_len..(frame + 1) * self.ovec_len
    }

    /// The code unit at a position of the code.
    pub fn op(&self, pos: usize) -> u8 {
        reader::op(self.code, pos)
    }

    /// A link in the code, `GET`.
    pub fn link(&self, pos: usize) -> usize {
        reader::link(self.code, pos)
    }

    /// A number of `IMM2_SIZE` code units in the code, `GET2`.
    pub fn imm2(&self, pos: usize) -> u32 {
        reader::imm2(self.code, pos)
    }

    /// The length of the item at a position of the code. An opcode that
    /// only damaged code has counts as one code unit.
    pub fn op_length(&self, pos: usize) -> usize {
        U::OP_LENGTHS
            .get(usize::from(self.op(pos)))
            .copied()
            .unwrap_or(1)
    }

    /// Code units of the pattern, such as a name or a character. Damaged
    /// code can lead past the end of the code, where there are none.
    pub fn units(&self, pos: usize, length: usize) -> &[U] {
        self.code
            .get(pos..pos.saturating_add(length))
            .unwrap_or_default()
    }

    /// The lower case of a character by the tables of the pattern, which
    /// cover the characters below 256. The others stay as they are,
    /// `TABLE_GET(c, mb->lcc, c)`.
    pub fn lcc(&self, c: u32) -> u32 {
        if c < 256 {
            u32::from(self.re.tables[LCC_OFFSET + c as usize])
        } else {
            c
        }
    }

    /// The other case of a character by the tables of the pattern,
    /// `TABLE_GET(c, mb->fcc, c)`.
    pub fn fcc(&self, c: u32) -> u32 {
        if c < 256 {
            u32::from(self.re.tables[FCC_OFFSET + c as usize])
        } else {
            c
        }
    }

    pub fn ctypes(&self, c: u32) -> u8 {
        self.re.tables[CTYPES_OFFSET + c as usize]
    }

    /// Tests for a newline at a position, `IS_NEWLINE`. A newline of a
    /// varying kind leaves its length in the match block, as in the
    /// original.
    pub fn is_newline(&mut self, ptr: usize) -> bool {
        let end = self.mb.end_subject;
        match self.mb.newline.at(&self.subject[..end], ptr, self.utf) {
            Some(length) => {
                if self.mb.newline.nltype != NLTYPE_FIXED {
                    self.mb.newline.nllen = length;
                }
                true
            }
            None => false,
        }
    }

    /// Tests for a newline before a position, `WAS_NEWLINE`.
    pub fn was_newline(&mut self, ptr: usize) -> bool {
        let nl = self.mb.newline;
        if nl.nltype != NLTYPE_FIXED {
            return match crate::newline::was_newline(self.subject, ptr, nl.nltype, self.utf) {
                Some(length) => {
                    self.mb.newline.nllen = length;
                    true
                }
                None => false,
            };
        }
        ptr >= nl.nllen
            && self.subject[ptr - nl.nllen].to_u32() == u32::from(nl.nl[0])
            && (nl.nllen == 1 || self.subject[ptr - nl.nllen + 1].to_u32() == u32::from(nl.nl[1]))
    }

    /// Notes a partial match at the end of the subject, `SCHECK_PARTIAL`.
    /// A hard partial match ends the match.
    pub fn scheck_partial(&mut self) -> Result<(), i32> {
        if self.mb.partial != 0
            && (self.fr().eptr > self.mb.start_used_ptr || self.mb.allowemptypartial)
        {
            self.mb.hitend = true;
            if self.mb.partial > 1 {
                return Err(PCRE2_ERROR_PARTIAL);
            }
        }
        Ok(())
    }

    /// `CHECK_PARTIAL`, for a position that may be before the end.
    pub fn check_partial(&mut self) -> Result<(), i32> {
        if self.fr().eptr >= self.mb.end_subject {
            self.scheck_partial()?;
        }
        Ok(())
    }

    /// Notes the end of the subject for a partial match, which a hard
    /// partial match returns at once.
    pub fn hit_end(&mut self) -> Result<(), i32> {
        if self.mb.partial != 0 {
            self.mb.hitend = true;
            if self.mb.partial > 1 {
                return Err(PCRE2_ERROR_PARTIAL);
            }
        }
        Ok(())
    }

    /// Runs the pattern at one start position. Returns `MATCH_MATCH`,
    /// `MATCH_NOMATCH`, a verb that reached the top or an error.
    pub fn run(&mut self, start_eptr: usize) -> i32 {
        if self.frames.is_empty() {
            self.frames.push(Frame::default());
        }
        let first = &mut self.frames[0];
        first.rdepth = 0;
        first.capture_last = 0;
        first.current_recurse = RECURSE_UNSET;
        first.start_match = start_eptr;
        first.eptr = start_eptr;
        first.mark = None;
        first.offset_top = 0;
        first.last_group_offset = PCRE2_UNSET;
        self.f = 0;
        self.branch_end = None;
        if let Err(rc) = self.new_frame(0, 0) {
            return rc;
        }

        let mut step = Step::Next;
        loop {
            let next = match step {
                Step::Next => self.execute(),
                Step::Recurse => {
                    let Rmatch {
                        ecode,
                        eptr,
                        rm,
                        group,
                    } = self.rmatch.get();
                    self.recurse(ecode, rm, group).map(|()| {
                        if eptr != PCRE2_UNSET {
                            self.fm().eptr = eptr;
                        }
                        Step::Next
                    })
                }
                Step::Return(rrc) => {
                    // RETURN_SWITCH of the original.
                    let frame = self.fr();
                    let (eptr, rdepth, back_frame) = (frame.eptr, frame.rdepth, frame.back_frame);
                    if eptr > self.mb.last_used_ptr {
                        self.mb.last_used_ptr = eptr;
                    }
                    if rdepth == 0 {
                        return rrc;
                    }
                    match self.f.checked_sub(back_frame) {
                        Some(f) => self.f = f,
                        None => return PCRE2_ERROR_INTERNAL,
                    }
                    self.mb.callout_flags |= PCRE2_CALLOUT_BACKTRACK;
                    self.resume(self.fr().return_id, rrc)
                }
            };
            match next {
                Ok(next) => step = next,
                Err(rc) => return rc,
            }
        }
    }

    /// Makes a new frame after the current one, `MATCH_RECURSE` of the
    /// original. The current frame resumes at `rm`.
    #[inline(always)]
    fn recurse(&mut self, ecode: usize, rm: u8, group: u32) -> Result<(), i32> {
        let n = self.f + 1;
        if n >= self.frames_ready {
            self.make_room(n)?;
        }

        // The parent is the frame before the new one. The new frame takes
        // the tail of the parent and its captures, as the copy of the
        // original does.
        let (before, after) = self.frames.split_at_mut(n);
        let (parent, frame) = (&mut before[self.f], &mut after[0]);
        parent.return_id = rm;
        frame.copy_tail(parent);
        frame.rdepth = parent.rdepth + 1;
        Self::start_frame(frame, n, ecode, group);
        let rdepth = frame.rdepth;
        // The vectors are short, and a loop saves the call of memmove().
        let length = self.ovec_len;
        let (before, after) = self.ovectors.split_at_mut(n * length);
        let from = &before[self.f * length..][..length];
        for (to, &value) in after[..length].iter_mut().zip(from) {
            *to = value;
        }
        self.f = n;
        self.count_frame(rdepth)
    }

    /// Makes room for frame `n` and those after it, as far as the frames of
    /// the original have room. The heap of the original grows when frame
    /// `n` does not fit into it, and the vectors of the port grow when they
    /// are short. Afterwards the frames below `frames_ready` need no check.
    #[cold]
    #[inline(never)]
    pub(super) fn make_room(&mut self, n: usize) -> Result<(), i32> {
        if (n + 1).saturating_mul(self.frame_size) >= self.heapframes_size {
            self.grow(n)?;
        }
        // The frames below `limit` fit into the heap of the original.
        let limit = self
            .heapframes_size
            .div_ceil(self.frame_size)
            .saturating_sub(1);
        if self.frames.len() <= n {
            let wanted = (n + 1).max(2 * self.frames.len()).min(limit.max(n + 1));
            self.frames
                .try_reserve(wanted - self.frames.len())
                .map_err(|_| PCRE2_ERROR_NOMEMORY)?;
            self.frames.resize(wanted, Frame::default());
        }
        let needed = self.frames.len() * self.ovec_len;
        if self.ovectors.len() < needed {
            self.ovectors
                .try_reserve(needed - self.ovectors.len())
                .map_err(|_| PCRE2_ERROR_NOMEMORY)?;
            self.ovectors.resize(needed, PCRE2_UNSET);
        }
        // Frame `n` is ready even where the heap of the original has just
        // the room for it.
        self.frames_ready = limit.min(self.frames.len()).max(n + 1);
        Ok(())
    }

    /// Sets up a frame to go on at `ecode`, `NEW_FRAME` of the original.
    /// `index` is the place of the frame.
    #[inline(always)]
    fn start_frame(frame: &mut Frame, index: usize, ecode: usize, group: u32) {
        frame.group_frame_type = group;
        frame.ecode = ecode;
        frame.back_frame = 1;
        if group != 0 {
            frame.last_group_offset = index;
            if group & GF_IDMASK == GF_RECURSE {
                frame.current_recurse = group & GF_DATAMASK;
            }
        }
    }

    /// Counts a new frame against the limits on the count and on the depth
    /// of frames, the rest of `NEW_FRAME` of the original.
    #[inline(always)]
    pub(super) fn count_frame(&mut self, rdepth: u32) -> Result<(), i32> {
        if self.mb.match_call_count >= self.mb.match_limit {
            return Err(PCRE2_ERROR_MATCHLIMIT);
        }
        self.mb.match_call_count += 1;
        if rdepth >= self.mb.match_limit_depth {
            return Err(PCRE2_ERROR_DEPTHLIMIT);
        }
        Ok(())
    }

    /// Sets up the current frame to go on at `ecode` and counts it.
    fn new_frame(&mut self, ecode: usize, group: u32) -> Result<(), i32> {
        let index = self.f;
        let frame = &mut self.frames[index];
        Self::start_frame(frame, index, ecode, group);
        let rdepth = frame.rdepth;
        self.count_frame(rdepth)
    }

    /// Doubles the size of the vector of frames as the original counts it,
    /// within the heap limit, which is in KiB. `n` frames are in use.
    fn grow(&mut self, n: usize) -> Result<(), i32> {
        let size = self.heapframes_size;
        let usedsize = n * self.frame_size;
        let mut newsize = if size >= usize::MAX / 2 {
            if size == usize::MAX - 1 {
                return Err(PCRE2_ERROR_NOMEMORY);
            }
            usize::MAX - 1
        } else {
            size * 2
        };

        let heap_limit = self.mb.heap_limit as usize;
        if newsize / 1024 >= heap_limit {
            let old_size = size / 1024;
            if heap_limit <= old_size {
                return Err(PCRE2_ERROR_HEAPLIMIT);
            }
            let mut max_delta = 1024 * (heap_limit - old_size);
            let over_bytes = size % 1024;
            if over_bytes != 0 {
                max_delta -= 1024 - over_bytes;
            }
            newsize = size + max_delta;
        }

        // With a heap limit the room may be too small for another frame.
        if newsize.saturating_sub(usedsize) < self.frame_size {
            return Err(PCRE2_ERROR_HEAPLIMIT);
        }
        self.heapframes_size = newsize;
        Ok(())
    }

    /// Runs the opcode at the code position of the current frame. It is
    /// part of the loop of `run()`, as the opcodes of the original are
    /// cases of one function.
    #[inline(always)]
    fn execute(&mut self) -> Outcome {
        let op = self.op(self.fr().ecode);
        self.fm().op = op;
        match op {
            OP_CLOSE => self.close(),
            OP_ASSERT_ACCEPT | OP_ACCEPT | OP_END => self.end(op),
            OP_ANY | OP_ALLANY | OP_ANYBYTE => self.any(op),
            OP_CHAR => self.char(),
            OP_CHARI => self.chari(),
            OP_NOT | OP_NOTI => self.not(op),
            OP_STAR..=OP_POSUPTOI => self.char_repeat(op),
            OP_NOTSTAR..=OP_NOTPOSUPTOI => self.not_repeat(op),
            OP_TYPESTAR..=OP_TYPEPOSUPTO => self.type_repeat(op),
            OP_CLASS | OP_NCLASS | OP_XCLASS | OP_ECLASS => self.class(),
            OP_PROP | OP_NOTPROP => self.prop(op),
            OP_EXTUNI => self.extuni(),
            OP_NOT_DIGIT..=OP_WORDCHAR => self.char_type(op),
            OP_ANYNL => self.anynl(),
            OP_NOT_HSPACE..=OP_VSPACE => self.space(op),
            OP_BRA => self.bra(),
            OP_CBRA | OP_SCBRA => {
                let number = self.imm2(self.fr().ecode + 1 + U::LINK_SIZE);
                self.group_loop(GF_CAPTURE | number)
            }
            OP_ONCE | OP_SCRIPT_RUN | OP_SBRA => self.group_loop(GF_NOCAPTURE),
            OP_ALT => Ok(self.alt()),
            OP_RECURSE => self.recursion(),
            // The list of groups after a call is read at the end of the
            // call. (*ACCEPT) in the call goes on at the list instead, for
            // which the original has no case.
            OP_CREF => Err(PCRE2_ERROR_INTERNAL),
            OP_ASSERT | OP_ASSERTBACK | OP_ASSERT_NA | OP_ASSERTBACK_NA => Ok(self.assert()),
            OP_ASSERT_NOT | OP_ASSERTBACK_NOT => Ok(self.assert_not()),
            OP_ASSERT_SCS => Ok(self.assert_scs()),
            OP_COND | OP_SCOND => self.cond(),
            OP_REVERSE => Ok(self.reverse()),
            OP_VREVERSE => Ok(self.vreverse()),
            OP_FAIL => Ok(Step::Return(MATCH_NOMATCH)),
            OP_CALLOUT | OP_CALLOUT_STR => Ok(self.callout_op()),
            OP_MARK | OP_COMMIT | OP_COMMIT_ARG | OP_PRUNE | OP_PRUNE_ARG | OP_SKIP
            | OP_SKIP_ARG | OP_THEN | OP_THEN_ARG => Ok(self.verb(op)),
            OP_REF | OP_REFI | OP_DNREF | OP_DNREFI => self.reference(op),
            OP_BRAZERO => Ok(self.brazero()),
            OP_BRAMINZERO => Ok(self.braminzero()),
            OP_SKIPZERO => Ok(self.skipzero()),
            OP_BRAPOSZERO | OP_BRAPOS | OP_SBRAPOS | OP_CBRAPOS | OP_SCBRAPOS => {
                Ok(self.brapos(op))
            }
            OP_KET | OP_KETRMIN | OP_KETRMAX | OP_KETRPOS => self.ket(op),
            OP_CIRC | OP_SOD | OP_DOLL | OP_EOD | OP_EODN | OP_CIRCM | OP_DOLLM | OP_SOM => {
                self.anchor(op)
            }
            OP_SET_SOM => {
                let frame = self.fm();
                frame.start_match = frame.eptr;
                frame.ecode += 1;
                Ok(Step::Next)
            }
            OP_NOT_WORD_BOUNDARY
            | OP_WORD_BOUNDARY
            | OP_NOT_UCP_WORD_BOUNDARY
            | OP_UCP_WORD_BOUNDARY => self.word_boundary(op),
            // The compiler writes no other opcode.
            _ => Err(PCRE2_ERROR_INTERNAL),
        }
    }

    /// Takes the work of the current frame up again after `RMATCH`, with
    /// the result of the frames after it. The `L_RM` labels of the
    /// original.
    #[inline(always)]
    fn resume(&mut self, rm: u8, rrc: i32) -> Outcome {
        match rm {
            RM1 => self.bra_resume(rrc),
            RM2 => self.group_loop_resume(rrc),
            RM3 => self.assert_resume(rrc),
            RM4 => Ok(self.assert_not_resume(rrc)),
            RM5 => self.cond_resume(rrc),
            RM6 | RM7 => Ok(self.ket_resume(rm, rrc)),
            RM8 => Ok(self.brapos_resume(rrc)),
            RM9 => Ok(self.brazero_resume(rrc)),
            RM10 => Ok(self.braminzero_resume(rrc)),
            RM11 => Ok(self.recursion_resume(rrc)),
            RM12 => Ok(self.mark_resume(rrc)),
            RM13..=RM19 | RM36 => Ok(self.verb_resume(rm, rrc)),
            RM20 => self.ref_min_resume(rrc),
            RM21 => Ok(self.ref_max_resume(rrc)),
            RM22 => Ok(self.ref_lengths_resume(rrc)),
            RM23 | RM100 | RM102 | RM200 => self.class_min_resume(rrc),
            RM24 | RM101 | RM103 | RM201 => self.class_max_resume(rm, rrc),
            RM25 | RM27 => self.char_min_resume(rrc),
            RM26 | RM28 => self.char_max_resume(rrc),
            RM29 | RM31 | RM204 | RM206 => self.not_min_resume(rrc),
            RM30 | RM32 | RM205 | RM207 => Ok(self.not_max_resume(rrc)),
            RM33 | RM218 => self.type_min_resume(rrc),
            RM34 | RM220 | RM221 => self.type_max_resume(rrc),
            RM35 => Ok(self.scond_resume(rrc)),
            RM37 => Ok(self.vreverse_resume(rrc)),
            RM38 => self.assert_scs_resume(rrc),
            RM39 => Ok(self.scs_ket_resume(rrc)),
            RM202 => self.wide_char_min_resume(rrc),
            RM203 => Ok(self.wide_char_max_resume(rrc)),
            RM208..=RM216 | RM222..=RM224 => self.prop_min_resume(rm, rrc),
            RM217 => self.extuni_min_resume(rrc),
            RM219 => Ok(self.extuni_max_resume(rrc)),
            _ => Err(PCRE2_ERROR_INTERNAL),
        }
    }
}
