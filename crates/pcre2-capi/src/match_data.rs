//! Blocks for the results of a match. After pcre2_match_data.c and
//! pcre2_match_next.c.

use std::ffi::c_int;
use std::ptr;

use pcre2_rs::{next_match, CodeUnit, Compiled, MatchData};

use crate::compile::{code_ref, CodeBlock, Pattern};
use crate::context::{memctl_from, GeneralContext};
use crate::memctl;

/// The size of `pcre2_match_data` before its vector of offsets in the
/// 64-bit build of the original.
const MATCH_DATA_HEADER_SIZE: usize = 120;

/// `pcre2_match_data`. Besides the results of the library it keeps the
/// pointers of the original for the functions that read a match later.
pub struct MatchDataBlock<U: CodeUnit> {
    pub data: MatchData<U>,
    /// The pattern of the last match, `match_data->code`.
    code: *const CodeBlock<U>,
    /// The subject of the last match and its length, `match_data->subject`.
    subject: *const U,
    subject_length: usize,
}

/// The pattern and the subject that a block points to.
#[derive(Clone, Copy)]
pub struct LastMatch<U: CodeUnit> {
    code: *const CodeBlock<U>,
    subject: *const U,
    subject_length: usize,
}

impl<U: CodeUnit> MatchDataBlock<U> {
    fn new(data: MatchData<U>) -> Self {
        MatchDataBlock {
            data,
            code: ptr::null(),
            subject: ptr::null(),
            subject_length: 0,
        }
    }

    /// The pattern and the subject that the block points to now.
    pub fn last(&self) -> LastMatch<U> {
        LastMatch {
            code: self.code,
            subject: self.subject,
            subject_length: self.subject_length,
        }
    }

    /// Points the block to a pattern and a subject before a substitution,
    /// which matches with the block, so that its callouts read them as in
    /// the original. `record()` afterwards takes back what the substitution
    /// left alone.
    pub fn point_to(&mut self, code: Pattern<'_, U>, subject: &[U]) -> LastMatch<U> {
        let before = self.last();
        self.code = code.block();
        self.subject = subject.as_ptr();
        self.subject_length = subject.len();
        before
    }

    /// Follows the library after a call with a pattern and a subject. The
    /// library notes them for a match and a failure to match. After any
    /// other error, the original forgets the subject. A call that left the
    /// block alone, such as a refused substitution of a match made before,
    /// leaves the pointers as they were before it.
    pub fn record(&mut self, before: LastMatch<U>, code: Pattern<'_, U>, subject: &[U]) {
        let LastMatch {
            code: old_code,
            subject: old_subject,
            subject_length,
        } = before;
        (self.code, self.subject, self.subject_length) = (old_code, old_subject, subject_length);
        if self.data.code_id() != code.id() {
            return;
        }
        self.code = code.block();
        match self.data.subject_id() {
            Some(id) if id == subject.as_ptr().addr() => {
                self.subject = subject.as_ptr();
                self.subject_length = subject.len();
            }
            Some(_) => {}
            None => {
                self.subject = ptr::null();
                self.subject_length = 0;
            }
        }
    }

    /// The pattern and the subject of the last match, or nothing before
    /// the first match. A copy of the subject that the match kept stands
    /// for the subject.
    ///
    /// # Safety
    ///
    /// The pattern and the subject of the last match are still alive, as
    /// the original requires.
    pub unsafe fn last_match(&self) -> Option<(Pattern<'_, U>, &[U])> {
        if self.code.is_null() {
            return None;
        }
        // SAFETY: the caller promises the pattern, which a match checked.
        let code = unsafe { Pattern::new(self.code) };
        let subject = match self.data.copied_subject() {
            Some(subject) => subject,
            None if self.subject.is_null() => &[],
            // SAFETY: the caller promises the subject.
            None => unsafe { std::slice::from_raw_parts(self.subject, self.subject_length) },
        };
        Some((code, subject))
    }
}

/// Runs a call of the library on the results of a block. With functions
/// of the caller in the context, the library works on the results apart
/// from the block, which shows a copy of them from before the call. A
/// callout can then read the block through the interface while the
/// library writes the results. The original also writes most of them at
/// the end of a match.
///
/// # Safety
///
/// `block` is a live block, and no reference to it is alive.
pub unsafe fn run_on<U: CodeUnit, R>(
    block: *mut MatchDataBlock<U>,
    callouts: bool,
    run: impl FnOnce(&mut MatchData<U>) -> R,
) -> R {
    if !callouts {
        // SAFETY: the caller promises the block, and no function of the
        // caller runs during the call.
        return run(unsafe { &mut (*block).data });
    }
    // SAFETY: the caller promises the block. The references end before
    // the call.
    let mut data = unsafe {
        let shown = (*block).data.clone();
        std::mem::replace(&mut (*block).data, shown)
    };
    let result = run(&mut data);
    // SAFETY: as above.
    unsafe { (*block).data = data };
    result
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
    let memctl = unsafe { memctl_from(gcontext) };
    memctl::new_object(&memctl, || MatchDataBlock::new(MatchData::new(oveccount)))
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
    let memctl = if gcontext.is_null() {
        // SAFETY: the pattern starts with its memory functions.
        unsafe { (*code).memctl }
    } else {
        // SAFETY: the caller promises a live context.
        unsafe { memctl_from(gcontext) }
    };
    memctl::new_object(&memctl, || {
        MatchDataBlock::new(MatchData::from_pattern(&pattern))
    })
}

/// `pcre2_get_match_data_size()`, the size of the block in the original.
pub fn size<U: CodeUnit>(block: &MatchDataBlock<U>) -> usize {
    MATCH_DATA_HEADER_SIZE + size_of_val(block.data.ovector())
}

/// `pcre2_get_mark()`. The mark is a name in the code of the pattern of
/// the last match, with its length in the code unit before it and a zero
/// after it, so the pointer stays good as long as the pattern.
///
/// # Safety
///
/// The pattern of the last match is still alive.
pub unsafe fn mark<U: CodeUnit>(block: &MatchDataBlock<U>) -> *const U {
    if block.code.is_null() {
        return ptr::null();
    }
    // SAFETY: the caller promises the pattern, which a match checked.
    let code = unsafe { Pattern::new(block.code) };
    match block.data.mark_offset() {
        Some(at) => code.real_code().code.as_ptr().wrapping_add(at),
        None => ptr::null(),
    }
}

/// `pcre2_next_match()`. Returns 1 with the start offset and the options
/// of the next match, or 0 when there is none.
///
/// # Safety
///
/// The pattern and the subject of the last match are alive, and the
/// pointers are valid.
pub unsafe fn next<U: CodeUnit>(
    block: &MatchDataBlock<U>,
    start_offset: *mut usize,
    options: *mut u32,
) -> c_int {
    // SAFETY: the caller promises the last match.
    let Some((code, subject)) = (unsafe { block.last_match() }) else {
        return 0;
    };
    match next_match(&block.data, &code, subject) {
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
