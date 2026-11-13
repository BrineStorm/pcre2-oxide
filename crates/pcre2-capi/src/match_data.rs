//! Blocks for the results of a match. After pcre2_match_data.c and
//! pcre2_match_next.c.

use std::ffi::c_int;
use std::ptr;

use pcre2_rs::{next_match, Code, CodeUnit, MatchData};

use crate::compile::{code_ref, CodeBlock};
use crate::context::{memctl_from, GeneralContext};
use crate::memctl;

/// The size of `pcre2_match_data` before its vector of offsets in the
/// 64-bit build of the original.
const MATCH_DATA_HEADER_SIZE: usize = 120;

/// `pcre2_match_data`. Besides the results of the library it keeps what
/// the original keeps for the functions that read a match later.
pub struct MatchDataBlock<U: CodeUnit> {
    pub data: MatchData<U>,
    /// The pattern of the last match, `match_data->code`.
    code: *const Code<U>,
    /// The subject of the last match and its length.
    subject: *const U,
    subject_length: usize,
    /// The mark of the last match with a zero after it, as the original
    /// points to the mark in the code. Empty without a mark.
    mark: Vec<U>,
}

impl<U: CodeUnit> MatchDataBlock<U> {
    fn new(data: MatchData<U>) -> Self {
        MatchDataBlock {
            data,
            code: ptr::null(),
            subject: ptr::null(),
            subject_length: 0,
            mark: Vec::new(),
        }
    }

    /// Notes the pattern, the subject and the mark of a match that just
    /// ended.
    pub fn record(&mut self, code: &Code<U>, subject: &[U]) {
        self.code = code;
        self.subject = subject.as_ptr();
        self.subject_length = subject.len();
        self.mark.clear();
        if let Some(mark) = self.data.mark() {
            self.mark.extend_from_slice(mark);
            self.mark.push(U::default());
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
    pub unsafe fn last_match(&self) -> Option<(&Code<U>, &[U])> {
        // SAFETY: the caller promises the pattern.
        let code = unsafe { self.code.as_ref() }?;
        let subject = match self.data.copied_subject() {
            Some(subject) => subject,
            None if self.subject.is_null() => &[],
            // SAFETY: the caller promises the subject.
            None => unsafe { std::slice::from_raw_parts(self.subject, self.subject_length) },
        };
        Some((code, subject))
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
    let memctl = unsafe { memctl_from(gcontext) };
    memctl::new_object(&memctl, MatchDataBlock::new(MatchData::new(oveccount)))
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
        // SAFETY: the pattern is a block of the interface.
        unsafe { memctl::memctl_of(code.cast()) }
    } else {
        // SAFETY: the caller promises a live context.
        unsafe { memctl_from(gcontext) }
    };
    memctl::new_object(
        &memctl,
        MatchDataBlock::new(MatchData::from_pattern(pattern)),
    )
}

/// `pcre2_get_match_data_size()`, the size of the block in the original.
pub fn size<U: CodeUnit>(block: &MatchDataBlock<U>) -> usize {
    MATCH_DATA_HEADER_SIZE + size_of_val(block.data.ovector())
}

/// `pcre2_get_mark()`. The mark ends with a zero.
pub fn mark<U: CodeUnit>(block: &MatchDataBlock<U>) -> *const U {
    if block.mark.is_empty() {
        ptr::null()
    } else {
        block.mark.as_ptr()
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
    match next_match(&block.data, code, subject) {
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
