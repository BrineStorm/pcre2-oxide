//! Blocks for the results of a match in the layout of the original. After
//! pcre2_match_data.c, pcre2_match_next.c and `pcre2_real_match_data` of
//! pcre2_intmodedep.h.
//!
//! A block is one request of the memory functions of its general context,
//! with the fields of the original in its first 120 bytes and the vector
//! of offsets after them. A match writes its results straight into the
//! block through `View`, so a callout of the caller reads the block as the
//! match leaves it. A substitution works in a block of the same layout, so
//! the library has one engine for each width.

use std::borrow::{Borrow, BorrowMut};
use std::cell::Cell;
use std::ffi::c_int;
use std::ptr;

use pcre2_oxide::raw::match_data::{Frames, InternalBlocks, Results, Word, WORD_BYTES};
use pcre2_oxide::raw::memory::{Block, Memory};
use pcre2_oxide::raw::{next_match, CodeUnit, Compiled, PCRE2_ERROR_FRESHMATCHDATA};

use crate::caller::CallerBlock;
use crate::compile::{code_ref, CodeBlock, Pattern};
use crate::context::{memctl_from, GeneralContext};
use crate::memctl::Memctl;

/// `PCRE2_MATCHEDBY_DFA_INTERPRETER`. The interpreter of `pcre2_match()`
/// is 0.
const MATCHEDBY_DFA_INTERPRETER: u8 = 1;

/// `PCRE2_MD_COPIED_SUBJECT`, the block keeps a copy of the subject.
const COPIED_SUBJECT: u8 = 0x01;

/// `pcre2_match_data`, the vector of offsets follows.
#[repr(C)]
pub struct MatchDataBlock<U: CodeUnit> {
    pub memctl: Memctl,
    /// The pattern of the last match.
    code: *const CodeBlock<U>,
    /// The subject of the last match, or its copy.
    subject: *const U,
    /// The name of the last mark in the code of the pattern.
    mark: *const U,
    heapframes: *mut Word,
    pub heapframes_size: usize,
    subject_length: usize,
    start_offset: usize,
    leftchar: usize,
    rightchar: usize,
    pub startchar: usize,
    matchedby: u8,
    flags: u8,
    pub oveccount: u16,
    options: u32,
    pub rc: c_int,
    /// Padding in the original. The port keeps here how many words at the
    /// start of the buffer of frames have a value, so that the next match
    /// does not write them again.
    ready: u32,
}

#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<MatchDataBlock<u8>>() == 120);

impl<U: CodeUnit> MatchDataBlock<U> {
    /// The vector of offsets after the fields, `pcre2_get_ovector_pointer()`.
    ///
    /// # Safety
    ///
    /// `block` is a live block.
    pub unsafe fn ovector(block: *mut Self) -> *mut usize {
        // SAFETY: the vector follows the fields in the same request.
        unsafe { block.add(1).cast() }
    }
}

/// `pcre2_match_data_create()`.
///
/// # Safety
///
/// `gcontext` is null or a live general context.
pub unsafe fn create<U: CodeUnit>(
    oveccount: u32,
    gcontext: *const GeneralContext,
) -> *mut MatchDataBlock<U> {
    // SAFETY: the caller promises a live context.
    create_in(oveccount, unsafe { memctl_from(gcontext) })
}

/// `pcre2_match_data_create()` with memory functions. The vector starts
/// with zeros, which a match overwrites.
fn create_in<U: CodeUnit>(oveccount: u32, memctl: Memctl) -> *mut MatchDataBlock<U> {
    let oveccount = oveccount.clamp(1, u32::from(u16::MAX)) as u16;
    let offsets = 2 * usize::from(oveccount);
    let size = size_of::<MatchDataBlock<U>>() + offsets * size_of::<usize>();
    let Some(block) = memctl.block::<usize>(size) else {
        return ptr::null_mut();
    };
    let block = block.into_raw().cast::<MatchDataBlock<U>>();
    // SAFETY: the block has room for the fields and the vector and is
    // aligned for a word.
    unsafe {
        block.write(MatchDataBlock {
            memctl,
            code: ptr::null(),
            subject: ptr::null(),
            mark: ptr::null(),
            heapframes: ptr::null_mut(),
            heapframes_size: 0,
            subject_length: 0,
            start_offset: 0,
            leftchar: 0,
            rightchar: 0,
            startchar: 0,
            matchedby: 0,
            flags: 0,
            oveccount,
            options: 0,
            rc: PCRE2_ERROR_FRESHMATCHDATA,
            ready: 0,
        });
        MatchDataBlock::ovector(block).write_bytes(0, offsets);
    }
    block
}

/// `pcre2_match_data_create_from_pattern()`. Without a general context the
/// block gets the memory functions of the pattern.
///
/// # Safety
///
/// `code` is null or a live pattern, `gcontext` null or a live context.
pub unsafe fn create_from_pattern<U: CodeUnit>(
    code: *const CodeBlock<U>,
    gcontext: *const GeneralContext,
) -> *mut MatchDataBlock<U> {
    // SAFETY: the caller promises a live pattern.
    let Ok(pattern) = (unsafe { code_ref(code) }) else {
        return ptr::null_mut();
    };
    let pairs = u32::from(pattern.real_code().top_bracket) + 1;
    let memctl = if gcontext.is_null() {
        // SAFETY: the caller promises a live pattern.
        unsafe { (*code).memctl }
    } else {
        // SAFETY: the caller promises a live context.
        unsafe { memctl_from(gcontext) }
    };
    create_in(pairs, memctl)
}

/// `pcre2_match_data_free()`. The frames, the copy of the subject and the
/// block go back in this order. Null is ignored.
///
/// # Safety
///
/// `block` is null or a live block.
pub unsafe fn free<U: CodeUnit>(block: *mut MatchDataBlock<U>) {
    // SAFETY: the caller promises a live block, whose functions are read
    // before it goes back.
    unsafe {
        let Some(fields) = block.as_ref() else {
            return;
        };
        let memctl = fields.memctl;
        if !fields.heapframes.is_null() {
            memctl.give_back(fields.heapframes.cast());
        }
        if fields.flags & COPIED_SUBJECT != 0 {
            memctl.give_back(fields.subject.cast_mut().cast());
        }
        memctl.give_back(block.cast());
    }
}

/// `pcre2_get_match_data_size()`.
pub fn size<U: CodeUnit>(block: &MatchDataBlock<U>) -> usize {
    size_of::<MatchDataBlock<U>>() + 2 * usize::from(block.oveccount) * size_of::<usize>()
}

/// `pcre2_get_mark()`. The mark is a name in the code of the pattern of
/// the last match, with its length in the code unit before it and a zero
/// after it, so the pointer stays good as long as the pattern.
pub fn mark<U: CodeUnit>(block: &MatchDataBlock<U>) -> *const U {
    block.mark
}

/// `pcre2_get_subject()`. The subject of the last match and its length.
/// The subject is the copy that the block keeps, if any, and null after
/// an error or a subject that was null.
pub fn subject<U: CodeUnit>(block: &MatchDataBlock<U>) -> (*const U, usize) {
    (block.subject, block.subject_length)
}

/// `pcre2_next_match()`. Returns 1 with the start offset and the options
/// of the next match, or 0 when there is none.
///
/// # Safety
///
/// `block` is a live block, the pattern and the subject of its last match
/// are alive, and the pointers are valid.
pub unsafe fn next<U: CodeUnit>(
    block: *const MatchDataBlock<U>,
    start_offset: *mut usize,
    options: *mut u32,
) -> c_int {
    // SAFETY: the caller promises the last match.
    let Some(view) = (unsafe { View::of_last_match(block) }) else {
        return 0;
    };
    match next_match(&view, &view.pattern, view.subject()) {
        Some((offset, next_options)) => {
            // SAFETY: the caller promises valid pointers.
            unsafe {
                start_offset.write(offset);
                options.write(next_options);
            }
            1
        }
        None => 0,
    }
}

/// A block as the library sees it during a call with a pattern. It reads
/// and writes the fields in place, so a callout of the caller can read the
/// block at any time.
pub struct View<'p, U: CodeUnit> {
    block: *mut MatchDataBlock<U>,
    /// The pattern of the call, which the code of the block points to
    /// after a match.
    pattern: Pattern<'p, U>,
    /// The subject as the caller passed it, for the block to note, as the
    /// original does, `pcre2_match()`. It can be null, which the library
    /// sees as an empty one, and it reaches all that the caller may read
    /// through it, such as the zero at its end.
    given: Option<*const U>,
}

impl<'p, U: CodeUnit> View<'p, U> {
    /// The view of a block for a call with a pattern.
    ///
    /// # Safety
    ///
    /// `block` is a live block that stays alive and in place while the
    /// view is used.
    pub unsafe fn new(block: *mut MatchDataBlock<U>, pattern: Pattern<'p, U>) -> Self {
        View {
            block,
            pattern,
            given: None,
        }
    }

    /// The view for a call with this subject of the caller.
    pub fn with_subject(self, given: *const U) -> Self {
        View {
            given: Some(given),
            ..self
        }
    }

    /// The pointer that the block notes for a subject of the call.
    fn subject_pointer(&self, subject: &[U]) -> *const U {
        self.given.unwrap_or(subject.as_ptr())
    }

    /// The view of a block with the pattern of its last match, which only
    /// reads the block. Nothing before the first match.
    ///
    /// # Safety
    ///
    /// `block` is a live block, and the pattern and the subject of its last
    /// match are alive.
    pub unsafe fn of_last_match(block: *const MatchDataBlock<U>) -> Option<Self> {
        // SAFETY: the caller promises the block and its pattern.
        unsafe {
            let code = (*block).code;
            (!code.is_null()).then(|| View::new(block.cast_mut(), Pattern::new(code)))
        }
    }

    /// The pattern of the view.
    pub fn pattern(&self) -> &Pattern<'p, U> {
        &self.pattern
    }

    /// The subject of the last match, or its copy. Empty after an error,
    /// which forgets the subject.
    pub fn subject(&self) -> &[U] {
        let fields = self.fields();
        if fields.subject.is_null() {
            return &[];
        }
        // SAFETY: the creator of the view promises the subject.
        unsafe { std::slice::from_raw_parts(fields.subject, fields.subject_length) }
    }

    fn fields(&self) -> &MatchDataBlock<U> {
        // SAFETY: the creator of the view promises the block. The
        // reference ends before anything writes the block.
        unsafe { &*self.block }
    }

    fn fields_mut(&mut self) -> &mut MatchDataBlock<U> {
        // SAFETY: as above, and only the view writes the fields.
        unsafe { &mut *self.block }
    }

    /// Whether the code of the block is the pattern of the view.
    fn own_pattern(&self) -> bool {
        ptr::eq(self.fields().code, self.pattern.block())
    }

    /// The code units of the pattern of the view.
    fn code_units(&self) -> *const U {
        self.pattern.real_code().code.as_ptr()
    }
}

impl<U: CodeUnit> Frames for View<'_, U> {
    type Buffer = CallerBlock<Word>;

    fn size(&self) -> usize {
        let fields = self.fields();
        if fields.heapframes.is_null() {
            0
        } else {
            fields.heapframes_size
        }
    }

    fn request(&self, bytes: usize) -> Option<Self::Buffer> {
        self.fields().memctl.block(bytes)
    }

    fn take(&mut self) -> Option<Self::Buffer> {
        // The size stays for a callout that asks for it, as in the
        // original, which uses the buffer in place.
        let fields = self.fields_mut();
        let start = std::mem::replace(&mut fields.heapframes, ptr::null_mut());
        if start.is_null() {
            return None;
        }
        let capacity = fields.heapframes_size / WORD_BYTES;
        let ready = (fields.ready as usize).min(capacity);
        // SAFETY: the buffer came from these functions with this size, and
        // its first `ready` words have a value.
        Some(unsafe { CallerBlock::from_raw(start, capacity, ready, fields.memctl) })
    }

    fn put(&mut self, buffer: Self::Buffer, bytes: usize) {
        let ready = u32::try_from(buffer.ready().len()).unwrap_or(u32::MAX);
        let fields = self.fields_mut();
        // A callout that matched again with this block left the buffer of
        // that match here, which goes back before this one takes its place.
        let left = std::mem::replace(&mut fields.heapframes, buffer.into_raw());
        if !left.is_null() {
            // SAFETY: the buffer came from these functions.
            unsafe { fields.memctl.give_back(left.cast()) };
        }
        fields.heapframes_size = bytes;
        fields.ready = ready;
    }

    fn grown(&self, bytes: usize) {
        // A callout sees the new size, `match()`. A callout that matched with
        // this block has left its buffer here, whose size has to stay.
        // SAFETY: the creator of the view promises the block, and no
        // reference to the fields is alive.
        unsafe {
            if (*self.block).heapframes.is_null() {
                (*self.block).heapframes_size = bytes;
            }
        }
    }

    fn clear(&mut self) {
        let fields = self.fields_mut();
        fields.heapframes_size = 0;
        fields.ready = 0;
        let start = std::mem::replace(&mut fields.heapframes, ptr::null_mut());
        // SAFETY: the buffer is null or came from these functions.
        unsafe { fields.memctl.give_back(start.cast()) };
    }
}

impl<U: CodeUnit> Results<U> for View<'_, U> {
    fn rc(&self) -> i32 {
        self.fields().rc
    }

    fn ovector(&self) -> &[usize] {
        let count = 2 * usize::from(self.fields().oveccount);
        // SAFETY: the block has the vector after its fields.
        unsafe { std::slice::from_raw_parts(MatchDataBlock::ovector(self.block), count) }
    }

    fn subject_length(&self) -> usize {
        self.fields().subject_length
    }

    fn start_offset(&self) -> usize {
        self.fields().start_offset
    }

    fn options(&self) -> u32 {
        self.fields().options
    }

    fn startchar(&self) -> usize {
        self.fields().startchar
    }

    fn matched_by_dfa(&self) -> bool {
        self.fields().matchedby == MATCHEDBY_DFA_INTERPRETER
    }

    fn code_id(&self) -> usize {
        // Another pattern may be gone, so only its address is compared,
        // as in the original. No pattern has its code at the end of the
        // address space.
        match self.fields().code {
            code if code.is_null() => 0,
            _ if self.own_pattern() => self.pattern.id(),
            _ => usize::MAX,
        }
    }

    fn mark_at(&self) -> Option<usize> {
        let mark = self.fields().mark;
        if mark.is_null() || !self.own_pattern() {
            return None;
        }
        let bytes = mark.addr().checked_sub(self.code_units().addr())?;
        Some(bytes / size_of::<U>())
    }

    fn is_subject(&self, subject: &[U]) -> bool {
        let fields = self.fields();
        subject.len() == fields.subject_length
            && (ptr::eq(self.subject_pointer(subject), fields.subject)
                || (fields.flags & COPIED_SUBJECT != 0 && self.subject() == subject))
    }

    #[inline(always)]
    fn release_subject(&mut self) {
        let fields = self.fields_mut();
        if fields.flags & COPIED_SUBJECT != 0 {
            // SAFETY: the copy is null or came from these functions.
            unsafe { fields.memctl.give_back(fields.subject.cast_mut().cast()) };
            fields.flags &= !COPIED_SUBJECT;
        }
        fields.subject = ptr::null();
        fields.subject_length = 0;
    }

    fn keep_subject(&mut self, subject: &[U]) -> bool {
        let fields = self.fields_mut();
        // The copy has a zero after the subject, which callers of
        // pcre2_get_subject() may want, and is made for an empty subject
        // too, `pcre2_match()`.
        fields.subject = ptr::null();
        let Some(mut copy) = fields
            .memctl
            .block::<U>(size_of_val(subject) + size_of::<U>())
        else {
            return false;
        };
        copy.extend_from(subject);
        copy.extend_from(&[U::default()]);
        fields.subject = copy.into_raw();
        fields.flags |= COPIED_SUBJECT;
        true
    }

    fn keeps_copy(&self) -> bool {
        self.fields().flags & COPIED_SUBJECT != 0
    }

    fn set_subject(&mut self, subject: Option<&[U]>) {
        let subject = subject.map_or(ptr::null(), |subject| self.subject_pointer(subject));
        self.fields_mut().subject = subject;
    }

    fn set_pattern(&mut self, _code_id: usize, mark: Option<usize>, options: u32, dfa: bool) {
        let code = self.pattern.block();
        let mark = match mark {
            Some(at) => self.code_units().wrapping_add(at),
            None => ptr::null(),
        };
        let fields = self.fields_mut();
        fields.code = code;
        fields.mark = mark;
        fields.options = options;
        fields.matchedby = u8::from(dfa);
    }

    fn set_lengths(&mut self, subject_length: usize, start_offset: usize) {
        let fields = self.fields_mut();
        fields.subject_length = subject_length;
        fields.start_offset = start_offset;
    }

    fn set_used(&mut self, leftchar: usize, rightchar: usize) {
        let fields = self.fields_mut();
        fields.leftchar = leftchar;
        fields.rightchar = rightchar;
    }

    fn offsets(&mut self) -> &[Cell<usize>] {
        let count = 2 * usize::from(self.fields().oveccount);
        // SAFETY: the block has the vector after its fields. A callout of
        // the caller may read it meanwhile, which cells allow.
        unsafe { std::slice::from_raw_parts(MatchDataBlock::ovector(self.block).cast(), count) }
    }

    fn set_startchar(&mut self, offset: usize) {
        self.fields_mut().startchar = offset;
    }

    fn set_rc(&mut self, rc: i32) {
        self.fields_mut().rc = rc;
    }
}

/// The memory functions and the pattern of a substitution, which make the
/// blocks that it works in, `pcre2_substitute()`.
pub struct Internal<'p, U: CodeUnit> {
    /// The functions of the match context, or of the pattern without one.
    pub memctl: Memctl,
    pub pattern: Pattern<'p, U>,
}

/// A block of a substitution, which goes back when this is dropped.
pub struct InternalView<'p, U: CodeUnit>(View<'p, U>);

impl<'p, U: CodeUnit> Internal<'p, U> {
    /// `pcre2_match_data_create()` with the functions of the substitution.
    fn block(&self, oveccount: u32) -> Option<InternalView<'p, U>> {
        let block = create_in(oveccount, self.memctl);
        // SAFETY: the block is alive until the view is dropped.
        (!block.is_null()).then(|| InternalView(unsafe { View::new(block, self.pattern) }))
    }
}

impl<'p, U: CodeUnit> InternalBlocks<U, View<'p, U>> for Internal<'p, U> {
    type Block = InternalView<'p, U>;

    fn create(&self, pairs: u32) -> Option<Self::Block> {
        self.block(pairs)
    }

    fn copy(&self, from: &View<'p, U>, pairs: usize) -> Option<Self::Block> {
        let oveccount = from.fields().oveccount;
        let copy = self.block(u32::from(oveccount))?;
        let offsets = 2 * pairs.min(usize::from(oveccount));
        // SAFETY: both blocks are alive and apart, with room for the
        // offsets. The copy keeps its own functions, which give it back,
        // and has neither the frames nor the copy of the subject of `from`.
        unsafe {
            copy.0.block.write(MatchDataBlock {
                memctl: self.memctl,
                heapframes: ptr::null_mut(),
                heapframes_size: 0,
                flags: from.fields().flags & !COPIED_SUBJECT,
                ready: 0,
                ..from.block.read()
            });
            MatchDataBlock::ovector(from.block)
                .copy_to_nonoverlapping(MatchDataBlock::ovector(copy.0.block), offsets);
        }
        Some(copy)
    }
}

impl<'p, U: CodeUnit> Borrow<View<'p, U>> for InternalView<'p, U> {
    fn borrow(&self) -> &View<'p, U> {
        &self.0
    }
}

impl<'p, U: CodeUnit> BorrowMut<View<'p, U>> for InternalView<'p, U> {
    fn borrow_mut(&mut self) -> &mut View<'p, U> {
        &mut self.0
    }
}

impl<U: CodeUnit> Drop for InternalView<'_, U> {
    fn drop(&mut self) {
        // SAFETY: the block is alive, and nothing uses it after this.
        unsafe { free(self.0.block) };
    }
}
