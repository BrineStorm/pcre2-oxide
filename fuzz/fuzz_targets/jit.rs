// Compares the native code of a pattern with the interpreter. The subject
// lies next to a page without access, and the debug assertions of the build
// turn on the checks of bounds inside the native code.

#![no_main]

mod common;

use std::cell::RefCell;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::{compile, PCRE2_MATCH_INVALID_UTF};
use pcre2_oxide_jit::fuzzing::{compare, Subjects};

thread_local! {
    static SUBJECTS: RefCell<Subjects> = RefCell::default();
}

fuzz_target!(|data: &[u8]| {
    let Some(input) = common::split(data, 2) else {
        return;
    };
    let (pattern, subject) = (input.bytes(0), input.bytes(1));
    let context = common::compile_context();
    let Ok(code) = compile(pattern, input.compile_options, Some(&context)) else {
        return;
    };
    // Two searches of invalid UTF without the check may differ. A pattern
    // for such text has the check always.
    let mut options = input.match_options;
    if input.compile_options & PCRE2_MATCH_INVALID_UTF == 0 && std::str::from_utf8(subject).is_err()
    {
        options &= !common::NO_CHECK;
    }
    SUBJECTS.with_borrow_mut(|subjects| {
        if let Err(why) = compare(&code, pattern, subject, options, subjects) {
            panic!("{why}");
        }
    });
});
