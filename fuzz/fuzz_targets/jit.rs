// Compares the native code of a pattern with the interpreter. The subject
// lies next to a page without access, and the debug assertions of the build
// turn on the checks of bounds inside the native code.

#![no_main]

#[allow(dead_code)]
mod common;

use std::cell::RefCell;

use libfuzzer_sys::fuzz_target;
use pcre2_oxide::raw::compile;
use pcre2_oxide_jit::fuzzing::{compare, Subjects};

thread_local! {
    static SUBJECTS: RefCell<Subjects> = RefCell::default();
}

fuzz_target!(|data: &[u8]| {
    let Some(input) = common::split(data, 2) else {
        return;
    };
    let pattern = input.parts[0];
    let subject = input.parts.get(1).copied().unwrap_or_default();
    let Ok(code) = compile(pattern, input.compile_options, None) else {
        return;
    };
    SUBJECTS.with_borrow_mut(|subjects| {
        if let Err(why) = compare(&code, pattern, subject, input.match_options, subjects) {
            panic!("{why}");
        }
    });
});
