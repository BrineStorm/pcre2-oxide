//! Matching and callouts. After the checks of the arguments at the start
//! of `pcre2_match()` in pcre2_match.c and of `pcre2_dfa_match()` in
//! pcre2_dfa_match.c, and `pcre2_callout_block` of pcre2.h.

use std::ffi::{c_int, c_void};
use std::ptr;

use pcre2_oxide::raw::internal::{PUBLIC_DFA_MATCH_OPTIONS, PUBLIC_MATCH_OPTIONS};
use pcre2_oxide::raw::{
    dfa_match_in, match_in, CalloutBlock, CodeUnit, LiveContext, MatchSettings, OffsetVector,
    PCRE2_ENDANCHORED, PCRE2_ERROR_BADOFFSET, PCRE2_ERROR_BADOFFSETLIMITVALUE,
    PCRE2_ERROR_BADOPTION, PCRE2_ERROR_DFA_UINVALID_UTF, PCRE2_ERROR_DFA_WSSIZE,
    PCRE2_ERROR_JIT_BADOPTION, PCRE2_ERROR_NOMEMORY, PCRE2_ERROR_NULL, PCRE2_MATCH_INVALID_UTF,
    PCRE2_PARTIAL_HARD, PCRE2_PARTIAL_SOFT, PCRE2_UNSET,
};

use crate::caller::CallerBlock;
use crate::compile::{code_ref, CodeBlock, Pattern};
use crate::context::{set, Data, MatchContext};
use crate::match_data::{MatchDataBlock, View};
use crate::memctl::Memctl;
use crate::strings::{room, units, within};

/// The pattern and the subject of a match.
type Arguments<'a, U> = (Pattern<'a, U>, &'a [U]);

/// The checks of a call that may match, in the order of the original.
struct Checks {
    start_offset: usize,
    options: u32,
    /// The options that the function accepts.
    public_options: u32,
    /// The offset limit of the context, or `PCRE2_UNSET`.
    offset_limit: usize,
    /// The size of the workspace of a DFA match.
    wscount: Option<usize>,
}

/// The offset limit of the context of the caller.
///
/// # Safety
///
/// `mcontext` is null or a live context.
unsafe fn offset_limit<U: CodeUnit>(mcontext: *const MatchContext<U>) -> usize {
    // SAFETY: the caller promises a live context or null.
    unsafe { mcontext.as_ref() }.map_or(PCRE2_UNSET, |context| context.offset_limit)
}

/// The arguments of a match after the checks of the original, which keeps
/// an error in them as the result of the match. The options, the offsets
/// and the limits of a DFA match come before the magic number and the width
/// of the pattern.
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
        if checks.offset_limit != PCRE2_UNSET && checks.offset_limit > subject.len() {
            return Err(PCRE2_ERROR_BADOFFSETLIMITVALUE);
        }
        if checks.wscount.is_some() {
            // SAFETY: the options lie at the same place in a pattern of
            // every width. A block that is no pattern may lie anywhere.
            let overall = unsafe { (&raw const (*code).header.overall_options).read_unaligned() };
            let partial = checks.options & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0;
            if partial && (overall | checks.options) & PCRE2_ENDANCHORED != 0 {
                return Err(PCRE2_ERROR_BADOPTION);
            }
            if overall & PCRE2_MATCH_INVALID_UTF != 0 {
                return Err(PCRE2_ERROR_DFA_UINVALID_UTF);
            }
        }
        // SAFETY: the caller promises a live pattern.
        Ok((unsafe { code_ref(code) }?, subject))
    })();
    checked.inspect_err(|&error| {
        // SAFETY: the caller promises a live block.
        unsafe { (*match_data).rc = error };
    })
}

/// Runs a match on a block with the settings of the context.
///
/// # Safety
///
/// `match_data` is a live block, and no reference to it is alive.
unsafe fn run_match<'p, U: CodeUnit>(
    code: Pattern<'p, U>,
    match_data: *mut MatchDataBlock<U>,
    mcontext: *const MatchContext<U>,
    given: *const U,
    run: impl FnOnce(&mut View<'p, U>, &MatchSettings<'_, U>) -> c_int,
) -> c_int {
    // The match works with a copy of the context, as the original copies
    // what it needs at the start. A callout may change or free the context.
    // SAFETY: the caller promises a live context or null.
    let live = unsafe { mcontext.as_ref() }.map(|context| context.live(ptr::null(), ptr::null()));
    let settings = live
        .as_ref()
        .map_or_else(MatchSettings::default, LiveContext::settings);
    // SAFETY: the caller promises the block.
    let mut view = unsafe { View::new(match_data, code) }.with_subject(given);
    run(&mut view, &settings)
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
        // SAFETY: the caller promises a live context or null.
        offset_limit: unsafe { offset_limit(mcontext) },
        wscount: None,
    };
    let given = subject;
    // SAFETY: the caller promises valid pointers.
    let (code, subject) = match unsafe { arguments(code, subject, length, match_data, checks) } {
        Ok(arguments) => arguments,
        Err(error) => return error,
    };
    // The frames of the match come from the memory functions of the block.
    // SAFETY: as above.
    unsafe {
        run_match(code, match_data, mcontext, given, |data, settings| {
            match_in(&code, subject, start_offset, options, settings, data)
        })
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
        // SAFETY: the caller promises a live context or null.
        offset_limit: unsafe { offset_limit(mcontext) },
        wscount: Some(wscount),
    };
    let given = subject;
    // SAFETY: the caller promises valid pointers.
    let (code, subject) = match unsafe { arguments(code, subject, length, match_data, checks) } {
        Ok(arguments) => arguments,
        Err(error) => return error,
    };
    // The memory of the match comes from the memory functions of the
    // context, or of the pattern without one.
    // SAFETY: as above, and the caller promises the workspace.
    unsafe {
        let workspace = room(workspace, wscount);
        let memctl = match mcontext.as_ref() {
            Some(context) => context.memctl,
            None => (*code.block()).memctl,
        };
        run_match(code, match_data, mcontext, given, |data, settings| {
            dfa_match_in(
                &code,
                subject,
                start_offset,
                options,
                data,
                settings,
                workspace,
                &memctl,
            )
        })
    }
}

/// `pcre2_jit_match()` of a build without JIT.
pub fn jit_match<U: CodeUnit>(match_data: &mut MatchDataBlock<U>) -> c_int {
    match_data.rc = PCRE2_ERROR_JIT_BADOPTION;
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

/// The offsets of a callout as `PCRE2_SIZE` values, with the block that has
/// them when they are a copy.
type Offsets = (*const usize, Option<CallerBlock<usize>>);

#[cfg(target_pointer_width = "64")]
fn offsets_of(vector: OffsetVector<'_>, _: &Memctl) -> Option<Offsets> {
    Some((vector.as_ptr(), None))
}

/// A word of a frame has 64 bits on every target, so the function of the
/// caller gets a copy where a size has another width.
#[cfg(not(target_pointer_width = "64"))]
fn offsets_of(vector: OffsetVector<'_>, memctl: &Memctl) -> Option<Offsets> {
    use pcre2_oxide::raw::memory::{Block, Memory};
    let mut copy = memctl.block(vector.len() * size_of::<usize>())?;
    let offsets = copy.extend(vector.len());
    for (to, from) in offsets.iter_mut().zip(vector.iter()) {
        *to = from;
    }
    Some((offsets.as_ptr(), Some(copy)))
}

/// The callout of the library that calls a callout function of the caller
/// with its data. `memctl` gives the memory of a copy of the offsets.
pub fn callout_of<U: CodeUnit>(
    callout: CalloutFnC<U>,
    data: *mut c_void,
    memctl: Memctl,
) -> impl Fn(&CalloutBlock<U>) -> i32 + Send + Sync {
    let data = Data(data);
    move |block: &CalloutBlock<U>| {
        let data = data;
        let in_code = |part: &[U]| within(block.pattern_code, part);
        let Some((offset_vector, _copy)) = offsets_of(block.offset_vector, &memctl) else {
            return PCRE2_ERROR_NOMEMORY;
        };
        let mut block = CalloutBlockC {
            version: block.version,
            callout_number: block.callout_number,
            capture_top: block.capture_top,
            capture_last: block.capture_last,
            offset_vector: offset_vector.cast_mut(),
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
    }
}
