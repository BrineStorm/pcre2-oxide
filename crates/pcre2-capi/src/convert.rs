//! Pattern conversion. After the checks of the arguments and the use of
//! the buffer in `pcre2_pattern_convert()` of pcre2_convert.c.

use std::ffi::c_int;

use pcre2_rs::{
    pattern_convert, pattern_convert_into, CodeUnit, PCRE2_ERROR_NOMEMORY, PCRE2_ERROR_NULL,
};

use crate::compile::units;
use crate::context::ConvertContext;
use crate::memctl::{self, Memctl};

/// `pcre2_pattern_convert()`. Without `buffptr` it gives the length of the
/// result. With a null in `*buffptr` the result comes in new memory of the
/// functions of the context, which the caller frees with
/// `pcre2_converted_pattern_free()`. Otherwise `*buffptr` is a buffer of
/// the caller with the room in `*bufflenptr`. `*bufflenptr` gets the length
/// of the result, or the offset of an error.
///
/// # Safety
///
/// The pointers are null or valid, the pattern as for `units`.
pub unsafe fn convert<U: CodeUnit>(
    pattern: *const U,
    length: usize,
    options: u32,
    buffptr: *mut *mut U,
    bufflenptr: *mut usize,
    cvcontext: *const ConvertContext,
) -> c_int {
    // SAFETY: the caller promises valid pointers.
    let Some(bufflen) = (unsafe { bufflenptr.as_mut() }) else {
        return PCRE2_ERROR_NULL;
    };
    if pattern.is_null() && length != 0 {
        *bufflen = 0;
        return PCRE2_ERROR_NULL;
    }
    // SAFETY: as above.
    let (pattern, context) = unsafe { (units(pattern, length), cvcontext.as_ref()) };
    let inner = context.map(|context| &context.inner);
    // SAFETY: as above.
    let buffer = unsafe { buffptr.as_mut() };
    let result = match buffer {
        Some(buffer) if !buffer.is_null() => {
            // SAFETY: the caller promises the room of the buffer.
            let room = unsafe { std::slice::from_raw_parts_mut(*buffer, *bufflen) };
            pattern_convert_into(pattern, options, room, inner)
        }
        _ => pattern_convert(pattern, options, inner).map(|converted| {
            let length = converted.len();
            if let Some(buffer) = buffer {
                let memctl = match context {
                    // SAFETY: the context is a block of the interface.
                    // The header lies before the context, out of the
                    // reach of a reference to it.
                    Some(_) => unsafe { memctl::memctl_of(cvcontext.cast()) },
                    None => Memctl::DEFAULT,
                };
                *buffer = memctl::new_string(&memctl, &converted);
            }
            length
        }),
    };
    match result {
        // SAFETY: as above.
        Ok(_) if unsafe { buffptr.as_ref() }.is_some_and(|buffer| buffer.is_null()) => {
            *bufflen = 0;
            PCRE2_ERROR_NOMEMORY
        }
        Ok(length) => {
            *bufflen = length;
            0
        }
        Err(error) => {
            *bufflen = error.offset;
            error.code
        }
    }
}
