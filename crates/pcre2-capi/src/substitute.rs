//! Substitution and its callouts. After the checks of the arguments at the
//! start of `pcre2_substitute()` in pcre2_substitute.c and
//! `pcre2_substitute_callout_block` of pcre2.h.

use std::ffi::{c_int, c_void};
use std::sync::Arc;

use pcre2_rs::{
    substitute_live, CodeUnit, MatchData, SubstituteCallout, SubstituteCalloutBlock,
    SubstituteCaseCallout, PCRE2_ERROR_BADOFFSET, PCRE2_ERROR_BADOPTION, PCRE2_ERROR_NOMEMORY,
    PCRE2_ERROR_NULL, PCRE2_PARTIAL_HARD, PCRE2_PARTIAL_SOFT, PCRE2_SUBSTITUTE_REPLACEMENT_ONLY,
    PCRE2_UNSET,
};

use crate::allocator::with_memctl_checked;
use crate::compile::{code_ref, CodeBlock};
use crate::context::{set, Data, MatchContext};
use crate::match_data::{run_on, MatchDataBlock};
use crate::memctl;
use crate::strings::units;

/// `pcre2_substitute()`. `blength` has the room of the buffer and gets the
/// length of the result, or an offset or a length that an error needs.
///
/// # Safety
///
/// The pointers are null or valid, the subject and the replacement as for
/// `units`, and the buffer has the room.
#[allow(clippy::too_many_arguments)]
pub unsafe fn substitute_<U: CodeUnit>(
    code: *const CodeBlock<U>,
    subject: *const U,
    length: usize,
    start_offset: usize,
    options: u32,
    match_data: *mut MatchDataBlock<U>,
    mcontext: *const MatchContext<U>,
    replacement: *const U,
    rlength: usize,
    buffer: *mut U,
    blength: *mut usize,
) -> c_int {
    // SAFETY: the caller promises valid pointers.
    let Some(blength) = (unsafe { blength.as_mut() }) else {
        return PCRE2_ERROR_NULL;
    };
    let room = *blength;
    *blength = PCRE2_UNSET;
    // The original refuses a partial match without the replacement alone
    // before it looks at the strings.
    let partial = options & (PCRE2_PARTIAL_HARD | PCRE2_PARTIAL_SOFT) != 0;
    if partial && options & PCRE2_SUBSTITUTE_REPLACEMENT_ONLY == 0 {
        return PCRE2_ERROR_BADOPTION;
    }
    if (replacement.is_null() && rlength != 0) || (subject.is_null() && length != 0) {
        return PCRE2_ERROR_NULL;
    }
    // SAFETY: the caller promises a live pattern.
    let code = match unsafe { code_ref(code) } {
        Ok(code) => code,
        // The match of the original checks the offset before the pattern.
        // SAFETY: the caller promises the subject.
        Err(_) if start_offset > unsafe { units(subject, length) }.len() => {
            return PCRE2_ERROR_BADOFFSET
        }
        Err(error) => return error,
    };
    // The memory of the substitution comes from the memory functions of
    // the match data, or else of the context, or else of the pattern, as
    // the original makes its own match data from them.
    // SAFETY: the caller promises live blocks or null.
    let memctl = unsafe {
        if !match_data.is_null() {
            memctl::memctl_of(match_data.cast())
        } else if let Some(context) = mcontext.as_ref() {
            context.memctl
        } else {
            (*code.block()).memctl
        }
    };
    // SAFETY: the caller promises the strings, the blocks and the room.
    let (rc, no_memory) = with_memctl_checked(memctl, || unsafe {
        let subject = units(subject, length);
        let replacement = units(replacement, rlength);
        let buffer: &mut [U] = if buffer.is_null() || room == 0 {
            &mut []
        } else {
            std::slice::from_raw_parts_mut(buffer, room)
        };
        // The context of the caller is read for each match and before each
        // substitute callout, as a callout may change it.
        let context = || mcontext.as_ref().map(MatchContext::core);
        let callouts = mcontext.as_ref().is_some_and(MatchContext::has_callouts);
        let mut call = |data: Option<&mut MatchData<U>>| {
            substitute_live(
                &code,
                subject,
                start_offset,
                options,
                data,
                &context,
                replacement,
                buffer,
                blength,
                &pcre2_rs::memory::Heap,
            )
        };
        // Each reference to the block ends within its statement, so that
        // callouts can read it.
        let Some(before) = match_data
            .as_mut()
            .map(|block| block.point_to(code, subject))
        else {
            return call(None);
        };
        let rc = run_on(match_data, callouts, |data| call(Some(data)));
        (*match_data).record(before, code, subject);
        rc
    });
    if no_memory {
        *blength = PCRE2_UNSET;
        return PCRE2_ERROR_NOMEMORY;
    }
    rc
}

/// `pcre2_substitute_callout_block`.
#[repr(C)]
pub struct SubstituteCalloutBlockC<U> {
    pub version: u32,
    pub input: *const U,
    pub output: *const U,
    pub output_offsets: [usize; 2],
    pub ovector: *mut usize,
    pub oveccount: u32,
    pub subscount: u32,
}

/// A substitute callout of the caller.
pub type SubstituteCalloutFnC<U> =
    unsafe extern "C" fn(*mut SubstituteCalloutBlockC<U>, *mut c_void) -> c_int;

/// A case callout of the caller. It gets the text, its length, the buffer,
/// the room of the buffer, the case and the data, and returns the length
/// of the result or `PCRE2_UNSET` for an error.
pub type CaseCalloutFnC<U> =
    unsafe extern "C" fn(*const U, usize, *mut U, usize, c_int, *mut c_void) -> usize;

/// `pcre2_set_substitute_callout()`.
///
/// # Safety
///
/// `mcontext` is null or a live context, and the function can be called
/// with `data` during each substitution with the context.
pub unsafe fn set_substitute_callout<U: CodeUnit>(
    mcontext: *mut MatchContext<U>,
    callout: Option<SubstituteCalloutFnC<U>>,
    data: *mut c_void,
) -> c_int {
    // SAFETY: the caller promises a live context.
    unsafe {
        set(mcontext, |context| {
            context.substitute_callout = callout;
            context.substitute_callout_data = data;
            0
        })
    }
}

/// The substitute callout of the library that calls a function of the
/// caller with its data.
pub fn substitute_callout_of<U: CodeUnit>(
    callout: SubstituteCalloutFnC<U>,
    data: *mut c_void,
) -> SubstituteCallout<U> {
    let data = Data(data);
    Arc::new(move |block: &SubstituteCalloutBlock<U>| {
        let data = data;
        let mut block = SubstituteCalloutBlockC {
            version: block.version,
            input: block.input.as_ptr(),
            output: block.output.as_ptr(),
            output_offsets: block.output_offsets,
            ovector: block.ovector.as_ptr().cast_mut(),
            oveccount: block.oveccount,
            subscount: block.subscount,
        };
        // SAFETY: the caller of the setter promises the function.
        unsafe { callout(&mut block, data.0) }
    })
}

/// `pcre2_set_substitute_case_callout()`. The function gets a copy of the
/// text and a buffer of its own, where the original passes one address for
/// both.
///
/// # Safety
///
/// As for `set_substitute_callout`.
pub unsafe fn set_substitute_case_callout<U: CodeUnit>(
    mcontext: *mut MatchContext<U>,
    callout: Option<CaseCalloutFnC<U>>,
    data: *mut c_void,
) -> c_int {
    // SAFETY: the caller promises a live context.
    unsafe {
        set(mcontext, |context| {
            context.substitute_case_callout = callout;
            context.substitute_case_callout_data = data;
            0
        })
    }
}

/// The substitute case callout of the library that calls a function of the
/// caller with its data.
pub fn case_callout_of<U: CodeUnit>(
    callout: CaseCalloutFnC<U>,
    data: *mut c_void,
) -> SubstituteCaseCallout<U> {
    let data = Data(data);
    Arc::new(move |input: &[U], output: &mut [U], to_case: i32| {
        let data = data;
        // SAFETY: the caller of the setter promises the function.
        unsafe {
            callout(
                input.as_ptr(),
                input.len(),
                output.as_mut_ptr(),
                output.len(),
                to_case,
                data.0,
            )
        }
    })
}
