//! Matching and callouts. After the checks of the arguments at the start
//! of `pcre2_match()` in pcre2_match.c and of `pcre2_dfa_match()` in
//! pcre2_dfa_match.c, and `pcre2_callout_block` of pcre2.h.

use std::ffi::{c_int, c_void};
use std::ptr;
use std::sync::Arc;

use pcre2_rs::internal::{PUBLIC_DFA_MATCH_OPTIONS, PUBLIC_MATCH_OPTIONS};
use pcre2_rs::{
    dfa_match_in, match_pattern, Callout, CalloutBlock, CodeUnit, MatchData, PCRE2_ERROR_BADOFFSET,
    PCRE2_ERROR_BADOPTION, PCRE2_ERROR_DFA_WSSIZE, PCRE2_ERROR_JIT_BADOPTION, PCRE2_ERROR_NOMEMORY,
    PCRE2_ERROR_NULL,
};

use crate::allocator::with_memctl_checked;
use crate::compile::{code_ref, CodeBlock, Pattern};
use crate::context::{set, Data, MatchContext};
use crate::match_data::{run_on, MatchDataBlock};
use crate::memctl::{self, Memctl};
use crate::strings::{units, within};

/// The pattern and the subject of a match.
type Arguments<'a, U> = (Pattern<'a, U>, &'a [U]);

/// The checks of a call that may match, in the order of the original.
struct Checks {
    start_offset: usize,
    options: u32,
    /// The options that the function accepts.
    public_options: u32,
    /// The size of the workspace of a DFA match.
    wscount: Option<usize>,
}

/// The arguments of a match after the checks of the original, which keeps
/// an error in them as the result of the match. The options and the offset
/// come before the magic number and the width of the pattern.
///
/// # Safety
///
/// The pointers are null or valid, the subject as for `units`.
unsafe fn arguments<'a, U: CodeUnit>(
    code: *const CodeBlock<U>,
    subject: *const U,
    length: usize,
    match_data: *mut MatchDataBlock<U>,
    checks: Checks,
) -> Result<Arguments<'a, U>, c_int> {
    if match_data.is_null() {
        return Err(PCRE2_ERROR_NULL);
    }
    let checked = (|| {
        if code.is_null() || (subject.is_null() && length != 0) {
            return Err(PCRE2_ERROR_NULL);
        }
        if checks.options & !checks.public_options != 0 {
            return Err(PCRE2_ERROR_BADOPTION);
        }
        // SAFETY: the caller promises the subject.
        let subject = unsafe { units(subject, length) };
        if checks.wscount.is_some_and(|wscount| wscount < 20) {
            return Err(PCRE2_ERROR_DFA_WSSIZE);
        }
        if checks.start_offset > subject.len() {
            return Err(PCRE2_ERROR_BADOFFSET);
        }
        // SAFETY: the caller promises a live pattern.
        Ok((unsafe { code_ref(code) }?, subject))
    })();
    checked.inspect_err(|&error| {
        // SAFETY: the caller promises a live block.
        unsafe { (*match_data).data.set_rc(error) };
    })
}

/// Runs a match on a block, with the memory functions of the original for
/// the match, and notes the pattern and the subject in the block.
///
/// # Safety
///
/// `match_data` is a live block, and no reference to it is alive.
unsafe fn run_match<U: CodeUnit>(
    (code, subject): Arguments<'_, U>,
    match_data: *mut MatchDataBlock<U>,
    mcontext: *const MatchContext<U>,
    memctl: Memctl,
    run: impl FnOnce(&mut MatchData<U>, Option<&pcre2_rs::MatchContext<U>>) -> c_int,
) -> c_int {
    // The match works with a copy of the context, as the original copies
    // what it needs at the start. A callout may change or free the context.
    // SAFETY: the caller promises a live context or null.
    let context = unsafe { mcontext.as_ref() }.map(MatchContext::core);
    let callouts = context
        .as_ref()
        .is_some_and(pcre2_rs::MatchContext::has_callouts);
    // SAFETY: the caller promises the block. Each reference to it ends
    // within its statement.
    unsafe {
        let before = (*match_data).last();
        let frames = (*match_data).data.heapframes_size();
        let (rc, no_memory) = with_memctl_checked(memctl, || {
            run_on(match_data, callouts, |data| run(data, context.as_ref()))
        });
        (*match_data).record(before, code, subject);
        if no_memory {
            // A buffer of frames that the functions of the caller had no
            // memory for came from the system. The original is left
            // without a buffer then, and asks for one at the next match.
            if (*match_data).data.heapframes_size() != frames {
                (*match_data).data.reset_heapframes();
            }
            (*match_data).data.set_rc(PCRE2_ERROR_NOMEMORY);
            return PCRE2_ERROR_NOMEMORY;
        }
        rc
    }
}

/// `pcre2_match()`.
///
/// # Safety
///
/// The pointers are null or valid, and the pattern and the subject stay
/// alive while the match data is read.
pub unsafe fn match_<U: CodeUnit>(
    code: *const CodeBlock<U>,
    subject: *const U,
    length: usize,
    start_offset: usize,
    options: u32,
    match_data: *mut MatchDataBlock<U>,
    mcontext: *const MatchContext<U>,
) -> c_int {
    let checks = Checks {
        start_offset,
        options,
        public_options: PUBLIC_MATCH_OPTIONS,
        wscount: None,
    };
    // SAFETY: the caller promises valid pointers.
    let (code, subject) = match unsafe { arguments(code, subject, length, match_data, checks) } {
        Ok(arguments) => arguments,
        Err(error) => return error,
    };
    // The frames of the match come from the memory functions of the block.
    // SAFETY: as above.
    unsafe {
        let memctl = memctl::memctl_of(match_data.cast());
        run_match(
            (code, subject),
            match_data,
            mcontext,
            memctl,
            |data, context| match_pattern(&code, subject, start_offset, options, data, context),
        )
    }
}

/// `pcre2_dfa_match()`.
///
/// # Safety
///
/// As for `match_`, and `workspace` has `wscount` integers.
#[allow(clippy::too_many_arguments)]
pub unsafe fn dfa_match_<U: CodeUnit>(
    code: *const CodeBlock<U>,
    subject: *const U,
    length: usize,
    start_offset: usize,
    options: u32,
    match_data: *mut MatchDataBlock<U>,
    mcontext: *const MatchContext<U>,
    workspace: *mut c_int,
    wscount: usize,
) -> c_int {
    let code = if workspace.is_null() {
        ptr::null()
    } else {
        code
    };
    let checks = Checks {
        start_offset,
        options,
        public_options: PUBLIC_DFA_MATCH_OPTIONS,
        wscount: Some(wscount),
    };
    // SAFETY: the caller promises valid pointers.
    let (code, subject) = match unsafe { arguments(code, subject, length, match_data, checks) } {
        Ok(arguments) => arguments,
        Err(error) => return error,
    };
    // The memory of the match comes from the memory functions of the
    // context, or of the pattern without one.
    // SAFETY: as above, and the caller promises the workspace.
    unsafe {
        let workspace = std::slice::from_raw_parts_mut(workspace, wscount);
        let memctl = match mcontext.as_ref() {
            Some(context) => context.memctl,
            None => (*code.block()).memctl,
        };
        run_match(
            (code, subject),
            match_data,
            mcontext,
            memctl,
            |data, context| {
                dfa_match_in(
                    &code,
                    subject,
                    start_offset,
                    options,
                    data,
                    context,
                    workspace,
                    &memctl,
                )
            },
        )
    }
}

/// `pcre2_jit_match()` of a build without JIT.
pub fn jit_match<U: CodeUnit>(match_data: &mut MatchDataBlock<U>) -> c_int {
    match_data.data.set_rc(PCRE2_ERROR_JIT_BADOPTION);
    PCRE2_ERROR_JIT_BADOPTION
}

/// `pcre2_callout_block`.
#[repr(C)]
pub struct CalloutBlockC<U> {
    pub version: u32,
    pub callout_number: u32,
    pub capture_top: u32,
    pub capture_last: u32,
    pub offset_vector: *mut usize,
    pub mark: *const U,
    pub subject: *const U,
    pub subject_length: usize,
    pub start_match: usize,
    pub current_position: usize,
    pub pattern_position: usize,
    pub next_item_length: usize,
    pub callout_string_offset: usize,
    pub callout_string_length: usize,
    pub callout_string: *const U,
    pub callout_flags: u32,
}

/// A callout function of the caller, `int (*)(pcre2_callout_block *, void *)`.
pub type CalloutFnC<U> = unsafe extern "C" fn(*mut CalloutBlockC<U>, *mut c_void) -> c_int;

/// `pcre2_set_callout()`. The mark and the string of a callout are
/// followed by a zero in the code, as in the original.
///
/// # Safety
///
/// `mcontext` is null or a live context, and the function can be called
/// with `data` during each match with the context.
pub unsafe fn set_callout<U: CodeUnit>(
    mcontext: *mut MatchContext<U>,
    callout: Option<CalloutFnC<U>>,
    data: *mut c_void,
) -> c_int {
    // SAFETY: the caller promises a live context.
    unsafe {
        set(mcontext, |context| {
            context.callout = callout;
            context.callout_data = data;
            0
        })
    }
}

/// The callout of the library that calls a callout function of the caller
/// with its data.
pub fn callout_of<U: CodeUnit>(callout: CalloutFnC<U>, data: *mut c_void) -> Callout<U> {
    let data = Data(data);
    Arc::new(move |block: &CalloutBlock<U>| {
        let data = data;
        let in_code = |part: &[U]| within(block.pattern_code, part);
        let mut block = CalloutBlockC {
            version: block.version,
            callout_number: block.callout_number,
            capture_top: block.capture_top,
            capture_last: block.capture_last,
            offset_vector: block.offset_vector.as_ptr().cast_mut(),
            mark: block.mark.map_or(ptr::null(), in_code),
            subject: block.subject.as_ptr(),
            subject_length: block.subject.len(),
            start_match: block.start_match,
            current_position: block.current_position,
            pattern_position: block.pattern_position,
            next_item_length: block.next_item_length,
            callout_string_offset: block.callout_string_offset,
            callout_string_length: block.callout_string.map_or(0, <[U]>::len),
            callout_string: block.callout_string.map_or(ptr::null(), in_code),
            callout_flags: block.callout_flags,
        };
        // SAFETY: the caller of the setter promises the function.
        unsafe { callout(&mut block, data.0) }
    })
}
