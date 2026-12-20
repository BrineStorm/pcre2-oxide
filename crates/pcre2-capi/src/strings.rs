//! The strings of the caller and pointers into the code of a pattern.

use pcre2_oxide::raw::{CodeUnit, PCRE2_ZERO_TERMINATED};

/// A pointer to a part of the code of a pattern, such as the name of a mark
/// or the string of a callout, that may reach the whole code. C reads the
/// length or the delimiter before such a part and the zero after it.
pub fn within<U>(code: &[U], part: &[U]) -> *const U {
    let at = (part.as_ptr().addr() - code.as_ptr().addr()) / size_of::<U>();
    code.as_ptr().wrapping_add(at)
}

/// The room of a buffer of the caller, which null has none of. The size
/// can be more than any object has, when the caller does not limit it. The
/// room then ends with the address space, which a buffer of a 32-bit program
/// can be close to.
///
/// # Safety
///
/// `buffer` is null or has room for what is written to it.
pub unsafe fn room<'a, T>(buffer: *mut T, size: usize) -> &'a mut [T] {
    if buffer.is_null() || size == 0 {
        return &mut [];
    }
    let most = (usize::MAX - buffer.addr()).min(isize::MAX as usize);
    let size = size.min(most / size_of::<T>());
    // SAFETY: the caller promises the room.
    unsafe { std::slice::from_raw_parts_mut(buffer, size) }
}

/// The units of a string of the caller. `PCRE2_ZERO_TERMINATED` measures
/// the string up to its zero. Null is an empty string. A length that no
/// object has ends as in `room()`.
///
/// # Safety
///
/// `string` is null or has `length` units, or a zero when the length is
/// `PCRE2_ZERO_TERMINATED`.
pub unsafe fn units<'a, U: CodeUnit>(string: *const U, length: usize) -> &'a [U] {
    if string.is_null() {
        return &[];
    }
    let length = if length == PCRE2_ZERO_TERMINATED {
        // SAFETY: the caller promises a zero.
        (0..)
            .take_while(|&i| unsafe { string.add(i).read() }.to_u32() != 0)
            .count()
    } else {
        length
    };
    let length = length.min(isize::MAX as usize / size_of::<U>());
    // SAFETY: the caller promises the units.
    unsafe { std::slice::from_raw_parts(string, length) }
}
