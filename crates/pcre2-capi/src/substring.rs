//! The captured strings of a match. After pcre2_substring.c.

use std::ffi::c_int;
use std::ptr;

use pcre2_oxide::raw::*;

use crate::compile::{code_ref, CodeBlock, Pattern};
use crate::match_data::{MatchDataBlock, View};
use crate::memctl::{self, new_string};
use crate::strings::units;

/// A function of the captured strings, run on the pattern of the last
/// match. Before a match there is nothing to read. Only the functions that
/// read the strings look at the subject, as the original's lengths read the
/// offsets only.
///
/// # Safety
///
/// `match_data` is null or a live block whose pattern of the last match is
/// alive, and so is its subject for a function that reads it.
unsafe fn with_match<U: CodeUnit>(
    match_data: *const MatchDataBlock<U>,
    run: impl FnOnce(&View<'_, U>, &Pattern<'_, U>) -> c_int,
) -> c_int {
    // SAFETY: the caller promises a live block.
    let Some(block) = (unsafe { match_data.as_ref() }) else {
        return PCRE2_ERROR_NULL;
    };
    // SAFETY: the caller promises the last match.
    match unsafe { View::of_last_match(match_data) } {
        Some(view) => run(&view, view.pattern()),
        None if block.rc < 0 => block.rc,
        None => PCRE2_ERROR_NULL,
    }
}

/// A name of the caller, which ends with a zero.
///
/// # Safety
///
/// `name` is null or ends with a zero.
unsafe fn name<'a, U: CodeUnit>(name: *const U) -> &'a [U] {
    // SAFETY: the caller promises the zero.
    unsafe { units(name, PCRE2_ZERO_TERMINATED) }
}

/// Writes a length for the caller unless the pointer is null.
fn put_size(sizeptr: *mut usize, size: usize) {
    if let Some(sizeptr) = ptr::NonNull::new(sizeptr) {
        // SAFETY: the caller of the interface promises a valid pointer.
        unsafe { sizeptr.write(size) }
    }
}

/// `pcre2_substring_length_bynumber()` and `_byname()`.
///
/// # Safety
///
/// As for `with_match`, the name as for `name` and `sizeptr` null or valid.
pub unsafe fn length<U: CodeUnit>(
    match_data: *const MatchDataBlock<U>,
    number: Option<u32>,
    string_name: *const U,
    sizeptr: *mut usize,
) -> c_int {
    // SAFETY: the caller promises the arguments.
    unsafe {
        with_match(match_data, |data, code| {
            let length = match number {
                Some(number) => substring_length_bynumber(data, code, number),
                None => substring_length_byname(data, code, name(string_name)),
            };
            length.map_or_else(
                |error| error,
                |length| {
                    put_size(sizeptr, length);
                    0
                },
            )
        })
    }
}

/// `pcre2_substring_copy_bynumber()` and `_byname()`. `sizeptr` has the
/// room of the buffer and gets the length of the string.
///
/// # Safety
///
/// As for `length`, and the buffer has the room.
pub unsafe fn copy<U: CodeUnit>(
    match_data: *const MatchDataBlock<U>,
    number: Option<u32>,
    string_name: *const U,
    buffer: *mut U,
    sizeptr: *mut usize,
) -> c_int {
    // SAFETY: the caller promises the arguments.
    unsafe {
        with_match(match_data, |data, code| {
            let subject = data.subject();
            let string = match number {
                Some(number) => substring_ref_bynumber(data, code, subject, number),
                None => substring_ref_byname(data, code, subject, name(string_name)),
            };
            // The room is read after the search for the group, whose
            // errors need no buffer.
            match string {
                Ok(string) if buffer.is_null() || string.len() >= *sizeptr => PCRE2_ERROR_NOMEMORY,
                Ok(string) => {
                    ptr::copy_nonoverlapping(string.as_ptr(), buffer, string.len());
                    buffer.add(string.len()).write(U::from_u32(0));
                    put_size(sizeptr, string.len());
                    0
                }
                Err(error) => error,
            }
        })
    }
}

/// `pcre2_substring_get_bynumber()` and `_byname()`. The string comes in
/// memory of the functions of the match data, with a zero after it.
///
/// # Safety
///
/// As for `length`, and `stringptr` is valid.
pub unsafe fn get<U: CodeUnit>(
    match_data: *const MatchDataBlock<U>,
    number: Option<u32>,
    string_name: *const U,
    stringptr: *mut *mut U,
    sizeptr: *mut usize,
) -> c_int {
    // SAFETY: the caller promises the arguments.
    unsafe {
        with_match(match_data, |data, code| {
            let subject = data.subject();
            let string = match number {
                Some(number) => substring_ref_bynumber(data, code, subject, number),
                None => substring_ref_byname(data, code, subject, name(string_name)),
            };
            match string {
                Ok(string) => {
                    let block = new_string(&(*match_data).memctl, string);
                    if block.is_null() {
                        return PCRE2_ERROR_NOMEMORY;
                    }
                    stringptr.write(block);
                    put_size(sizeptr, string.len());
                    0
                }
                Err(error) => error,
            }
        })
    }
}

/// `pcre2_substring_list_get()`. One block has the pointers to the
/// strings with a null after them, the lengths when the caller asks for
/// them, and the strings, each with a zero.
///
/// # Safety
///
/// As for `with_match`, `listptr` is valid and `lengthsptr` null or valid.
pub unsafe fn list_get<U: CodeUnit>(
    match_data: *const MatchDataBlock<U>,
    listptr: *mut *mut *mut U,
    lengthsptr: *mut *mut usize,
) -> c_int {
    // SAFETY: the caller promises the arguments.
    unsafe {
        with_match(match_data, |data, _| {
            let strings = match substring_list_ref(data, data.subject()) {
                Ok(strings) => strings,
                Err(error) => return error,
            };
            let count = strings.len();
            let Some(size) = substring_list_bytes(strings.clone(), !lengthsptr.is_null()) else {
                return PCRE2_ERROR_NOMEMORY;
            };
            let pointers = (count + 1) * size_of::<*mut U>();
            let lengths = if lengthsptr.is_null() {
                0
            } else {
                count * size_of::<usize>()
            };
            let block = memctl::new_with_memctl(&(*match_data).memctl, size);
            if block.is_null() {
                return PCRE2_ERROR_NOMEMORY;
            }
            let list = block.cast::<*mut U>();
            let sizes = block.add(pointers).cast::<usize>();
            let mut text = block.add(pointers + lengths).cast::<U>();
            for (i, string) in strings.enumerate() {
                ptr::copy_nonoverlapping(string.as_ptr(), text, string.len());
                text.add(string.len()).write(U::default());
                list.add(i).write(text);
                if !lengthsptr.is_null() {
                    sizes.add(i).write(string.len());
                }
                text = text.add(string.len() + 1);
            }
            list.add(count).write(ptr::null_mut());
            listptr.write(list);
            if !lengthsptr.is_null() {
                lengthsptr.write(sizes);
            }
            0
        })
    }
}

/// `pcre2_substring_nametable_scan()`. With a place for them it gives the
/// first and the last entry of the name in the table and returns the size
/// of an entry. Without, it returns the number of the group when only one
/// group has the name.
///
/// # Safety
///
/// `code` is null or a live pattern, the name as for `name`, and the
/// pointers null or valid.
pub unsafe fn nametable_scan<U: CodeUnit>(
    code: *const CodeBlock<U>,
    string_name: *const U,
    firstptr: *mut *const U,
    lastptr: *mut *const U,
) -> c_int {
    // SAFETY: the caller promises a live pattern.
    let code = match unsafe { code_ref(code) } {
        Ok(code) => code,
        Err(error) => return error,
    };
    // SAFETY: the caller promises the name.
    let string_name = unsafe { name(string_name) };
    if firstptr.is_null() {
        return substring_number_from_name(&code, string_name)
            .map_or_else(|error| error, |number| number as c_int);
    }
    let (first, last) = match substring_nametable_scan(&code, string_name) {
        Ok(entries) => entries,
        Err(error) => return error,
    };
    let re = code.real_code();
    let entry_size = usize::from(re.name_entry_size);
    let table = re.name_table.as_ptr();
    // SAFETY: the entries lie in the table, and the caller promises the
    // pointers.
    unsafe {
        firstptr.write(table.add(first * entry_size));
        if !lastptr.is_null() {
            lastptr.write(table.add(last * entry_size));
        }
    }
    entry_size as c_int
}

/// `pcre2_substring_number_from_name()`.
///
/// # Safety
///
/// `code` is null or a live pattern and the name as for `name`.
pub unsafe fn number_from_name<U: CodeUnit>(
    code: *const CodeBlock<U>,
    string_name: *const U,
) -> c_int {
    // SAFETY: the caller promises a live pattern.
    let code = match unsafe { code_ref(code) } {
        Ok(code) => code,
        Err(error) => return error,
    };
    // SAFETY: the caller promises the name.
    match substring_number_from_name(&code, unsafe { name(string_name) }) {
        Ok(number) => number as c_int,
        Err(error) => error,
    }
}
