//! The block that a match fills in. After pcre2_match_data.c.
//!
//! The block takes its memory from the memory functions it was made with,
//! with the requests of the original. These are the block itself with its
//! vector of offsets, the buffer of the backtracking frames, which stays
//! for the next match, and the copy of the subject that a match can keep.
//!
//! A match sees the block through `Frames` and `Results`, so that the C
//! interface can give it a block in the layout of the original.

mod frames;

use std::cell::Cell;
use std::fmt;

use crate::code_unit::CodeUnit;
use crate::compile::Compiled;
use crate::consts::{PCRE2_ERROR_NOMATCH, PCRE2_ERROR_PARTIAL};
use crate::memory::{Block, Heap, Memory};

pub use frames::{Frames, Word, WORD_BYTES};

/// The size of `pcre2_match_data` before its vector of offsets in the
/// 64-bit build of the original, `offsetof(pcre2_match_data, ovector)`.
const HEADER_SIZE: usize = 120;

/// What a match writes to the block of its results at its end,
/// pcre2_match.c 8143-8220.
#[derive(Debug, Clone, Copy)]
pub struct Outcome<'a, U: CodeUnit = u8> {
    /// The return code.
    pub rc: i32,
    /// The address of the code of the pattern.
    pub code_id: usize,
    /// Where the name of the mark starts in the code of the pattern.
    pub mark: Option<usize>,
    /// The options of the match.
    pub options: u32,
    /// The subject, which a block notes for a match, a partial match and a
    /// failure to match.
    pub subject: &'a [U],
    pub start_offset: usize,
    /// The offset at which the match started, or of a bad UTF character.
    pub startchar: usize,
    /// The offsets of the leftmost code unit that a match or a partial
    /// match looked at and after the rightmost one. Any other result
    /// leaves them as they are.
    pub used: Option<(usize, usize)>,
    /// The match was made by the DFA interpreter.
    pub dfa: bool,
}

impl<U: CodeUnit> Outcome<'_, U> {
    /// The original writes the length of the subject and the start offset
    /// for a match, also when its copy of the subject fails, for a partial
    /// match and for a failure to match. An error keeps those of the last
    /// match, pcre2_match.c 8155-8218, pcre2_dfa_match.c 4082-4145.
    pub fn writes_lengths(&self) -> bool {
        self.used.is_some() || self.rc == PCRE2_ERROR_NOMATCH
    }
}

/// The name of a mark that starts at an offset in the code of a pattern,
/// after the code unit with its length.
pub fn mark_name<U: CodeUnit, P: Compiled<U> + ?Sized>(
    code: &P,
    at: Option<usize>,
) -> Option<&[U]> {
    let code = code.real_code().code;
    let at = at?;
    let length = code.get(at.checked_sub(1)?)?.to_u32() as usize;
    code.get(at..at.checked_add(length)?)
}

/// The results of a match in a block, as `pcre2_match()` and
/// `pcre2_dfa_match()` write them and the functions that use a match
/// read them.
pub trait Results<U: CodeUnit> {
    /// The return code of the last match.
    fn rc(&self) -> i32;

    /// The offsets of the last match, two for each pair that it may set.
    fn ovector(&self) -> &[usize];

    /// The length of the subject of the last match.
    fn subject_length(&self) -> usize;

    fn start_offset(&self) -> usize;

    /// The options of the last match.
    fn options(&self) -> u32;

    /// The offset at which the last match started, or of a bad UTF
    /// character.
    fn startchar(&self) -> usize;

    /// The last match was made by the DFA interpreter.
    fn matched_by_dfa(&self) -> bool;

    /// The address of the code of the pattern of the last match, which
    /// `RealCode::id()` gives, or zero before a match.
    fn code_id(&self) -> usize;

    /// Where the name of the last mark starts in the code of the pattern.
    fn mark_at(&self) -> Option<usize>;

    /// Whether a subject is the one of the last match. It is when it has
    /// the address of that subject, or the text of the copy that the match
    /// kept, and its length. pcre2_substitute.c 859-864.
    fn is_subject(&self, subject: &[U]) -> bool;

    /// Gives back the copy of the subject that an earlier match kept and
    /// forgets the subject, pcre2_match.c 7110-7116.
    fn release_subject(&mut self);

    /// Keeps a copy of the subject of a match, pcre2_match.c 8165-8179.
    /// False when there is no memory for it.
    fn keep_subject(&mut self, subject: &[U]) -> bool;

    /// The vector of offsets, two for each pair that a match may set. A
    /// callout of a C program can read the vector while a match runs, so
    /// a match writes it through cells.
    fn offsets(&mut self) -> &[Cell<usize>];

    /// Notes the offset of a bad UTF character in the subject.
    fn set_startchar(&mut self, offset: usize);

    /// Notes the leftmost code unit that a substitution looked at, which
    /// is the start of the subject for an error before its first match.
    fn set_leftchar(&mut self, offset: usize);

    /// Notes the return code of a match that ended with an error before
    /// it started.
    fn set_rc(&mut self, rc: i32);

    /// Notes the start of a match of the DFA interpreter, which has no
    /// mark and points to no subject until it ends, pcre2_dfa_match.c
    /// 3718-3722.
    fn start_dfa(&mut self, code_id: usize, options: u32);

    /// Notes the result of a match at its end.
    fn set(&mut self, outcome: &Outcome<'_, U>);
}

/// The copy of the subject of a block.
enum Kept<U: CodeUnit, M: Memory> {
    No,
    /// The copy of an empty subject, which takes no memory. The original
    /// gives it back as a null pointer.
    Empty,
    Copy(M::Block<U>),
}

/// The results of a match, `pcre2_match_data` of the original, for a
/// subject of 8-bit code units unless `U` says otherwise. `M` is the
/// memory of the block, the memory of Rust unless the block is made with
/// `new_in()`.
pub struct MatchData<U: CodeUnit = u8, M: Memory = Heap> {
    // The first three fields are dropped in this order, in which
    // `pcre2_match_data_free()` gives their blocks back.
    /// The buffer of the frames of the last match, kept for the next one.
    frames: Option<M::Block<Word>>,
    /// The copy of the subject that `PCRE2_COPY_MATCHED_SUBJECT` asks for
    /// after a match.
    kept: Kept<U, M>,
    /// The block of the size of `pcre2_match_data`. The original has its
    /// fields in the first 120 bytes and the vector of offsets after
    /// them. The port has the fields here, and the offsets of the match
    /// and of the captured strings, two for each, at the start of the
    /// block.
    block: M::Block<usize>,
    memory: M,
    /// The size of the buffer of frames in bytes.
    heapframes_size: usize,
    /// The number of pairs in the vector of offsets that a match uses,
    /// which is at most the number that the block has room for.
    pub(crate) oveccount: u16,
    /// The return code of the last match.
    pub(crate) rc: i32,
    /// Where the name of the mark of the last match starts in the code of
    /// the pattern. The original passes a pointer to it, with the length
    /// of the name in the code unit before it and a zero after it.
    pub(crate) mark_at: Option<usize>,
    pub(crate) subject_length: usize,
    pub(crate) start_offset: usize,
    /// The offsets of the leftmost and of the rightmost code unit that the
    /// match looked at.
    pub(crate) leftchar: usize,
    pub(crate) rightchar: usize,
    /// The offset at which the match started, or of a bad UTF character.
    pub(crate) startchar: usize,
    /// The options of the last match.
    pub(crate) options: u32,
    /// The address of the code of the pattern of the last match, or zero
    /// before a match. The original keeps a pointer to the pattern, which
    /// a substitution compares with its own.
    pub(crate) code_id: usize,
    /// The address of the subject of the last match, for a match or a
    /// failure to match that kept no copy. The original keeps the pointer,
    /// which a substitution compares with its own.
    pub(crate) subject_id: Option<usize>,
    /// The last match was made by the DFA interpreter, whose results a
    /// substitution cannot use.
    pub(crate) matched_by_dfa: bool,
}

impl<U: CodeUnit, M: Memory> fmt::Debug for MatchData<U, M> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MatchData")
            .field("rc", &self.rc)
            .field("ovector", &self.ovector())
            .field("mark_at", &self.mark_at)
            .field("startchar", &self.startchar)
            .field("leftchar", &self.leftchar)
            .field("rightchar", &self.rightchar)
            .field("heapframes_size", &self.heapframes_size)
            .finish_non_exhaustive()
    }
}

impl<U: CodeUnit> MatchData<U> {
    /// A block with room for `oveccount` pairs of offsets,
    /// `pcre2_match_data_create()`. The count is at least 1 and at most
    /// 65535.
    pub fn new(oveccount: u32) -> Self {
        Self::new_in(oveccount, Heap).expect("memory for the results of a match")
    }

    /// A block with a pair for the whole match and for each capture group
    /// of a pattern, `pcre2_match_data_create_from_pattern()`.
    pub fn from_pattern<P: Compiled<U> + ?Sized>(code: &P) -> Self {
        Self::new(u32::from(code.real_code().top_bracket) + 1)
    }
}

impl<U: CodeUnit> Clone for MatchData<U> {
    /// A copy of the results. The frames of the last match are working
    /// memory, which can be large, and the copy starts without them.
    fn clone(&self) -> Self {
        self.try_clone().expect("memory for the results of a match")
    }
}

impl<U: CodeUnit, M: Memory> MatchData<U, M> {
    /// `new()` with the memory functions of the block, which get the one
    /// request of `pcre2_match_data_create()`. Gives nothing when the
    /// request fails.
    pub fn new_in(oveccount: u32, memory: M) -> Option<Self> {
        let oveccount = oveccount.clamp(1, u32::from(u16::MAX)) as u16;
        let offsets = 2 * usize::from(oveccount);
        let mut block = memory.block::<usize>(HEADER_SIZE + offsets * size_of::<usize>())?;
        if block.extend(offsets).len() < offsets {
            return None;
        }
        Some(MatchData {
            frames: None,
            kept: Kept::No,
            block,
            memory,
            heapframes_size: 0,
            oveccount,
            rc: 0,
            mark_at: None,
            subject_length: 0,
            start_offset: 0,
            leftchar: 0,
            rightchar: 0,
            startchar: 0,
            options: 0,
            code_id: 0,
            subject_id: None,
            matched_by_dfa: false,
        })
    }

    /// `from_pattern()` with the memory functions of the block.
    pub fn from_pattern_in<P: Compiled<U> + ?Sized>(code: &P, memory: M) -> Option<Self> {
        Self::new_in(u32::from(code.real_code().top_bracket) + 1, memory)
    }

    /// A copy of the results, as `clone()`, for a block of any memory
    /// functions. It has the copy of the subject and no frames. Gives
    /// nothing when they have no memory for it.
    pub fn try_clone(&self) -> Option<Self> {
        let mut copy = Self::new_in((self.room() / 2) as u32, self.memory.clone())?;
        copy.block.ready_mut().copy_from_slice(self.block.ready());
        if let Some(kept) = self.copied_subject() {
            if !copy.keep_subject(kept) {
                return None;
            }
        }
        copy.oveccount = self.oveccount;
        copy.rc = self.rc;
        copy.mark_at = self.mark_at;
        copy.subject_length = self.subject_length;
        copy.start_offset = self.start_offset;
        copy.leftchar = self.leftchar;
        copy.rightchar = self.rightchar;
        copy.startchar = self.startchar;
        copy.options = self.options;
        copy.code_id = self.code_id;
        copy.subject_id = self.subject_id;
        copy.matched_by_dfa = self.matched_by_dfa;
        Some(copy)
    }

    /// The block that a substitution works in when it starts from a match
    /// of the caller, pcre2_substitute.c 898-915. It has the results of
    /// that match with the first `pairs` pairs of its offsets, and no
    /// frames and no copy of the subject.
    pub(crate) fn results_of<D: Results<U> + ?Sized>(
        from: &D,
        pairs: usize,
        request: &M,
        kept: M,
    ) -> Option<Self> {
        let offsets = from.ovector();
        let mut copy = Self::new_in((offsets.len() / 2) as u32, request.clone())?;
        copy.block = kept.adopt(copy.block);
        copy.memory = kept;
        let count = (2 * pairs).min(offsets.len());
        copy.block.ready_mut()[..count].copy_from_slice(&offsets[..count]);
        copy.rc = from.rc();
        copy.mark_at = from.mark_at();
        copy.subject_length = from.subject_length();
        copy.start_offset = from.start_offset();
        copy.startchar = from.startchar();
        copy.options = from.options();
        copy.code_id = from.code_id();
        copy.matched_by_dfa = from.matched_by_dfa();
        Some(copy)
    }

    /// The count of offsets that the block has room for.
    fn room(&self) -> usize {
        self.block.ready().len()
    }

    /// The offsets of the match and of the captured strings,
    /// `pcre2_get_ovector_pointer()`. An unset pair has `PCRE2_UNSET`
    /// twice.
    pub fn ovector(&self) -> &[usize] {
        &self.block.ready()[..2 * usize::from(self.oveccount)]
    }

    /// The number of pairs in the vector of offsets,
    /// `pcre2_get_ovector_count()`.
    pub fn ovector_count(&self) -> u32 {
        u32::from(self.oveccount)
    }

    /// Lets a match use fewer pairs of the vector without a new one, as the
    /// test driver of the original does with the field. The count stays
    /// within 1 and the room of the vector.
    #[doc(hidden)]
    pub fn set_ovector_count(&mut self, count: u32) {
        let room = (self.room() / 2) as u32;
        self.oveccount = count.clamp(1, room) as u16;
    }

    /// Sets every offset that a match can use to a value, which the test
    /// driver uses to see the offsets that a match leaves alone.
    #[doc(hidden)]
    pub fn fill_ovector(&mut self, value: usize) {
        self.ovector_mut().fill(value);
    }

    /// The offsets for a caller that may change them, such as a C program
    /// with the pointer of `pcre2_get_ovector_pointer()`.
    pub fn ovector_mut(&mut self) -> &mut [usize] {
        let count = 2 * usize::from(self.oveccount);
        &mut self.block.ready_mut()[..count]
    }

    /// The return code of the last match.
    pub fn rc(&self) -> i32 {
        self.rc
    }

    /// Records an error in the arguments of a match that the C interface
    /// finds before the match, which the original keeps as the result.
    #[doc(hidden)]
    pub fn set_rc(&mut self, rc: i32) {
        self.rc = rc;
    }

    /// The copy of the subject that `PCRE2_COPY_MATCHED_SUBJECT` asked the
    /// last match to keep.
    pub fn copied_subject(&self) -> Option<&[U]> {
        match &self.kept {
            Kept::No => None,
            Kept::Empty => Some(&[]),
            Kept::Copy(block) => Some(block.ready()),
        }
    }

    /// Where the last mark of the match starts in the code of the pattern,
    /// for the pointer of `pcre2_get_mark()`.
    #[doc(hidden)]
    pub fn mark_offset(&self) -> Option<usize> {
        self.mark_at
    }

    /// The address of the code of the pattern of the last match, which
    /// `Code::id()` gives for the same pattern, or zero before a match.
    #[doc(hidden)]
    pub fn code_id(&self) -> usize {
        self.code_id
    }

    /// The address of the subject of the last match or failure to match,
    /// unless the match kept a copy or ended with another error.
    #[doc(hidden)]
    pub fn subject_id(&self) -> Option<usize> {
        self.subject_id
    }

    /// The last mark of the match, `pcre2_get_mark()`. The name is a part
    /// of the code of the pattern of the match, as in the original, so
    /// the block keeps no copy of it. Another pattern gives nothing.
    pub fn mark<'a, P: Compiled<U> + ?Sized>(&self, code: &'a P) -> Option<&'a [U]> {
        if code.real_code().id() != self.code_id {
            return None;
        }
        mark_name(code, self.mark_at)
    }

    /// The offset at which the match started, or the offset of a bad UTF
    /// character, `pcre2_get_startchar()`.
    pub fn startchar(&self) -> usize {
        self.startchar
    }

    /// The offset of the leftmost code unit that the match looked at.
    pub fn leftchar(&self) -> usize {
        self.leftchar
    }

    /// The offset after the rightmost code unit that the match looked at.
    pub fn rightchar(&self) -> usize {
        self.rightchar
    }

    /// The size of the buffer of the backtracking frames of the block,
    /// `pcre2_get_match_data_heapframes_size()`.
    pub fn heapframes_size(&self) -> usize {
        self.heapframes_size
    }

    /// Drops the frames that the block keeps for the next match, as the
    /// test driver of the original does before it looks for the least heap
    /// limit.
    #[doc(hidden)]
    pub fn reset_heapframes(&mut self) {
        self.clear();
    }
}

impl<U: CodeUnit, M: Memory> Frames for MatchData<U, M> {
    type Buffer = M::Block<Word>;

    fn size(&self) -> usize {
        self.heapframes_size
    }

    fn renew(&mut self, bytes: usize) -> bool {
        self.clear();
        self.frames = self.memory.block(bytes);
        if self.frames.is_some() {
            self.heapframes_size = bytes;
        }
        self.frames.is_some()
    }

    fn take(&mut self) -> Option<Self::Buffer> {
        // A match that does not come back, as after a panic of a callout,
        // leaves a block without a buffer.
        self.heapframes_size = 0;
        self.frames.take()
    }

    fn put(&mut self, buffer: Self::Buffer, bytes: usize) {
        self.frames = Some(buffer);
        self.heapframes_size = bytes;
    }

    fn grow(&self, buffer: &mut Self::Buffer, bytes: usize, used: usize) -> bool {
        let Some(mut larger) = self.memory.block::<Word>(bytes) else {
            return false;
        };
        let ready = buffer.ready();
        larger.extend_from(ready.get(..used).unwrap_or(ready));
        // The old buffer goes back after the new one is there.
        drop(std::mem::replace(buffer, larger));
        true
    }

    fn clear(&mut self) {
        self.heapframes_size = 0;
        match self.frames.take() {
            Some(buffer) => drop(buffer),
            None => self.memory.free_null(),
        }
    }
}

impl<U: CodeUnit, M: Memory> Results<U> for MatchData<U, M> {
    fn rc(&self) -> i32 {
        self.rc
    }

    fn ovector(&self) -> &[usize] {
        MatchData::ovector(self)
    }

    fn subject_length(&self) -> usize {
        self.subject_length
    }

    fn start_offset(&self) -> usize {
        self.start_offset
    }

    fn options(&self) -> u32 {
        self.options
    }

    fn startchar(&self) -> usize {
        self.startchar
    }

    fn matched_by_dfa(&self) -> bool {
        self.matched_by_dfa
    }

    fn code_id(&self) -> usize {
        self.code_id
    }

    fn mark_at(&self) -> Option<usize> {
        self.mark_at
    }

    fn is_subject(&self, subject: &[U]) -> bool {
        subject.len() == self.subject_length
            && (self.subject_id == Some(subject.as_ptr().addr())
                || self.copied_subject() == Some(subject))
    }

    fn release_subject(&mut self) {
        match std::mem::replace(&mut self.kept, Kept::No) {
            Kept::No => {}
            Kept::Empty => self.memory.free_null(),
            Kept::Copy(copy) => drop(copy),
        }
        self.subject_id = None;
    }

    fn keep_subject(&mut self, subject: &[U]) -> bool {
        if subject.is_empty() {
            self.kept = Kept::Empty;
            return true;
        }
        let Some(mut copy) = self.memory.block::<U>(size_of_val(subject)) else {
            return false;
        };
        copy.extend_from(subject);
        self.kept = Kept::Copy(copy);
        true
    }

    fn offsets(&mut self) -> &[Cell<usize>] {
        Cell::from_mut(self.ovector_mut()).as_slice_of_cells()
    }

    fn set_startchar(&mut self, offset: usize) {
        self.startchar = offset;
    }

    fn set_leftchar(&mut self, offset: usize) {
        self.leftchar = offset;
    }

    fn set_rc(&mut self, rc: i32) {
        self.rc = rc;
    }

    fn start_dfa(&mut self, code_id: usize, options: u32) {
        self.code_id = code_id;
        self.subject_id = None;
        self.mark_at = None;
        self.matched_by_dfa = true;
        self.options = options;
    }

    fn set(&mut self, outcome: &Outcome<'_, U>) {
        self.rc = outcome.rc;
        self.code_id = outcome.code_id;
        self.mark_at = outcome.mark;
        self.options = outcome.options;
        self.matched_by_dfa = outcome.dfa;
        self.startchar = outcome.startchar;
        if let Some((leftchar, rightchar)) = outcome.used {
            self.leftchar = leftchar;
            self.rightchar = rightchar;
        }
        // A match that kept a copy of the subject points to the copy. A
        // match and a failure to match point to the subject, and any
        // other result points to nothing.
        let noted =
            outcome.rc >= 0 || matches!(outcome.rc, PCRE2_ERROR_NOMATCH | PCRE2_ERROR_PARTIAL);
        if outcome.writes_lengths() {
            self.subject_length = outcome.subject.len();
            self.start_offset = outcome.start_offset;
        }
        self.subject_id =
            (noted && matches!(self.kept, Kept::No)).then(|| outcome.subject.as_ptr().addr());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::tests::Recorder;

    #[test]
    fn count_of_pairs_is_kept_in_its_limits() {
        assert_eq!(MatchData::<u8>::new(0).ovector_count(), 1);
        assert_eq!(MatchData::<u8>::new(3).ovector().len(), 6);
        assert_eq!(MatchData::<u8>::new(70_000).ovector_count(), 65_535);
        let mut data = MatchData::<u8>::new(4);
        data.set_ovector_count(2);
        assert_eq!(data.ovector().len(), 4);
        data.set_ovector_count(9);
        assert_eq!(data.ovector_count(), 4);
    }

    #[test]
    fn a_block_makes_the_requests_of_the_original() {
        // `pcre2_match_data_create()` asks for 120 bytes and 16 for each
        // pair, and `pcre2_match_data_free()` gives the frames, the copy
        // of the subject and the block back in this order.
        let memory = Recorder::default();
        let mut data = MatchData::<u8, _>::new_in(3, memory.clone()).unwrap();
        assert_eq!(memory.take(), "+168");
        assert!(data.renew(20480));
        assert!(data.keep_subject(b"abc"));
        assert_eq!(memory.take(), "-null +20480 +3");
        assert_eq!(data.copied_subject(), Some(&b"abc"[..]));
        drop(data);
        assert_eq!(memory.take(), "-20480 -3 -168");

        for (pairs, request) in [(0, "+136"), (70_000, "+1048680")] {
            let data = MatchData::<u8, _>::new_in(pairs, memory.clone());
            assert_eq!(memory.take(), request);
            drop(data);
            memory.take();
        }
        let none = Recorder {
            budget: Some(0),
            ..Recorder::default()
        };
        assert!(MatchData::<u8, _>::new_in(1, none.clone()).is_none());
        assert_eq!(none.take(), "+136!");
    }

    #[test]
    fn the_buffer_of_frames_is_renewed_and_grows_like_the_original() {
        let memory = Recorder::default();
        let mut data = MatchData::<u8, _>::new_in(1, memory.clone()).unwrap();
        memory.take();

        // A block without a buffer frees a null pointer before the
        // request, pcre2_match.c 7506.
        assert!(data.renew(20480));
        assert_eq!(
            (memory.take().as_str(), data.size()),
            ("-null +20480", 20480)
        );
        assert!(data.renew(49200));
        assert_eq!(
            (memory.take().as_str(), data.size()),
            ("-20480 +49200", 49200)
        );

        // A larger buffer is there before the old one goes back, and has
        // the words that are in use.
        let mut buffer = data.take().unwrap();
        assert_eq!(data.size(), 0);
        buffer.extend(4)[3].set_whole(7);
        assert!(data.grow(&mut buffer, 98400, 4));
        assert_eq!(memory.take(), "+98400 -49200");
        assert_eq!((buffer.capacity(), buffer.ready().len()), (12300, 4));
        assert_eq!(buffer.ready()[3].whole(), 7);
        data.put(buffer, 98400);
        assert_eq!(data.heapframes_size(), 98400);

        // The driver drops the buffer, and drops nothing as a null
        // pointer.
        data.reset_heapframes();
        data.reset_heapframes();
        assert_eq!((memory.take().as_str(), data.size()), ("-98400 -null", 0));

        // A request that fails leaves the block without a buffer, and a
        // failed growth leaves the buffer as it is.
        let memory = Recorder {
            budget: Some(2),
            ..Recorder::default()
        };
        let mut data = MatchData::<u8, _>::new_in(1, memory.clone()).unwrap();
        assert!(data.renew(20480));
        let mut buffer = data.take().unwrap();
        assert!(!data.grow(&mut buffer, 40960, 0));
        assert_eq!(buffer.capacity(), 2560);
        data.put(buffer, 20480);
        assert!(!data.renew(40960));
        assert_eq!(data.size(), 0);
        assert_eq!(memory.take(), "+136 -null +20480 +40960! -20480 +40960!");
    }

    #[test]
    fn the_copy_of_a_subject_goes_back_before_the_next_match() {
        let memory = Recorder::default();
        let mut data = MatchData::<u8, _>::new_in(1, memory.clone()).unwrap();
        memory.take();
        data.release_subject();
        assert_eq!(memory.take(), "");

        // The copy of an empty subject is a null pointer in the original,
        // which it frees like any copy.
        assert!(data.keep_subject(b""));
        assert_eq!(data.copied_subject(), Some(&b""[..]));
        data.release_subject();
        assert_eq!(
            (memory.take().as_str(), data.copied_subject()),
            ("-null", None)
        );

        assert!(data.keep_subject(b"abcd"));
        data.release_subject();
        assert_eq!(memory.take(), "+4 -4");

        let none = Recorder {
            budget: Some(1),
            ..Recorder::default()
        };
        let mut data = MatchData::<u16, _>::new_in(1, none.clone()).unwrap();
        assert!(!data.keep_subject(&[1, 2]));
        assert_eq!(
            (none.take().as_str(), data.copied_subject()),
            ("+136 +4!", None)
        );
    }

    #[test]
    fn an_error_keeps_the_subject_length_and_start_offset_of_the_last_match() {
        use crate::compile::compile;
        use crate::consts::{
            PCRE2_COPY_MATCHED_SUBJECT, PCRE2_ERROR_MATCHLIMIT, PCRE2_ERROR_NOMEMORY,
        };
        use crate::context::MatchContext;
        use crate::dfa_match::dfa_match;
        use crate::r#match::match_pattern;

        let code = compile(b"^(a+)+$", 0, None).unwrap();
        let mut limit = MatchContext::new();
        limit.set_match_limit(10);
        let lengths = |data: &MatchData<u8, Recorder>| (data.subject_length(), data.start_offset());
        let memory = Recorder::default();
        let mut data = MatchData::new_in(2, memory.clone()).unwrap();
        assert_eq!(
            match_pattern(&code, b"xaaa", 1, 0, &mut data, None),
            PCRE2_ERROR_NOMATCH
        );
        assert_eq!(lengths(&data), (4, 1));
        let rc = match_pattern(&code, b"aaaaaaaaab", 0, 0, &mut data, Some(&limit));
        assert_eq!((rc, lengths(&data)), (PCRE2_ERROR_MATCHLIMIT, (4, 1)));
        let mut workspace = [0; 100];
        let rc = dfa_match(&code, b"aaaaaa", 0, 0, &mut data, None, &mut workspace);
        assert_eq!((rc, lengths(&data)), (1, (6, 0)));

        // A match whose copy of the subject fails has written them.
        let memory = Recorder {
            budget: Some(2),
            ..Recorder::default()
        };
        let mut data = MatchData::new_in(2, memory.clone()).unwrap();
        let rc = match_pattern(&code, b"aa", 0, PCRE2_COPY_MATCHED_SUBJECT, &mut data, None);
        assert_eq!((rc, lengths(&data)), (PCRE2_ERROR_NOMEMORY, (2, 0)));
    }

    #[test]
    fn a_copy_of_a_block_has_its_results_and_no_frames() {
        let memory = Recorder::default();
        let mut data = MatchData::<u8, _>::new_in(2, memory.clone()).unwrap();
        data.ovector_mut().copy_from_slice(&[1, 2, 3, 4]);
        data.set_ovector_count(1);
        data.rc = 5;
        assert!(data.renew(20480));
        assert!(data.keep_subject(b"ab"));
        memory.take();

        let copy = data.try_clone().unwrap();
        assert_eq!(memory.take(), "+152 +2");
        assert_eq!(
            (copy.rc(), copy.ovector(), copy.size()),
            (5, &[1, 2][..], 0)
        );
        assert_eq!(copy.copied_subject(), Some(&b"ab"[..]));
        drop(copy);
        assert_eq!(memory.take(), "-2 -152");

        let copy = MatchData::results_of(&data, 1, &memory, memory.clone()).unwrap();
        assert_eq!(
            (memory.take().as_str(), copy.copied_subject()),
            ("+136", None)
        );
        assert_eq!((copy.rc(), copy.ovector()), (5, &[1, 2][..]));
    }
}
